//! Pure archive-to-archive transplant planner for `bob ref reparent`.
//!
//! `plan_task_move` keeps refusing archive destinations. This module plans a
//! closed reading-task subtree from one `done/` archive into another under
//! its close-month heading, reusing collect-done pairing/insertion and the
//! shared transplant repair sequence.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use crate::native::{
    collect_done::{
        self, append_archive_blocks, archive_frontmatter, archive_wiki_link,
        ensure_source_done_tasks_frontmatter, has_task_tag, leading_indent_len,
        pair::{ArchiveLookup, ArchivePairIndex, SourceLookup},
        source_wiki_link, split_line_ending, task_block_end,
        trailing_block_id_in_line, vault_relative_link_target,
        MovedBlockTarget, MovedBlockTargets,
    },
    intentions::{
        fields::canonical_subject, repair::rewrite_owned_moved_links,
    },
    periods::note::carry_rewrite_digests,
    ref_tasks::{self, is_open_mark},
    task_dependencies::dependency_id,
    task_move::{
        self, transplant, IdCollisionPolicy, MoveRecord, VaultSnapshot,
    },
    vault_links::NoteIndex,
};

#[derive(Debug)]
pub(super) struct ArchiveError {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
}

impl ArchiveError {
    fn new(
        code: &'static str,
        message: impl Into<String>,
        hint: Option<&str>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.map(str::to_string),
        }
    }

    fn binding(message: impl Into<String>, related: &[PathBuf]) -> Self {
        let mut message = message.into();
        if !related.is_empty() {
            message.push_str(" (");
            message.push_str(
                &related
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            message.push(')');
        }
        Self::new(
            "archive_binding_conflict",
            message,
            Some(
                "repair the archive pairing, then retry; do not restore unless you want the task live",
            ),
        )
    }
}

#[derive(Debug)]
pub(super) struct ArchivePlan {
    pub postimages: BTreeMap<PathBuf, String>,
    pub moves: Vec<MoveRecord>,
    pub dest_archive: PathBuf,
    #[allow(dead_code)]
    pub source_archive: PathBuf,
    pub dest_line: usize,
    pub block_id: String,
    pub same_archive: bool,
    pub embed_route: String,
}

pub(super) fn plan_archive_transplant(
    staged: &VaultSnapshot,
    source_archive: &Path,
    block_id: &str,
    dest_parent: &Path,
) -> Result<ArchivePlan, ArchiveError> {
    let pairs = ArchivePairIndex::from_contents(&staged.notes);
    let source_bound = match pairs.for_archive(source_archive) {
        ArchiveLookup::Bound(bound) => bound,
        ArchiveLookup::Orphan { archive } => {
            return Err(ArchiveError::binding(
                format!(
                    "source archive {} has no resolvable parent",
                    archive.display()
                ),
                &[archive],
            ));
        }
        ArchiveLookup::Refused { reason, related } => {
            return Err(ArchiveError::binding(
                format!(
                    "source archive {} binding is unsafe ({reason})",
                    source_archive.display()
                ),
                &related,
            ));
        }
    };
    let dest_archive = match pairs.for_source(dest_parent) {
        SourceLookup::Bound(bound) => bound.archive,
        SourceLookup::Missing { canonical_archive } => canonical_archive
            .ok_or_else(|| {
                ArchiveError::binding(
                    format!(
                        "cannot compute a canonical archive for {}",
                        dest_parent.display()
                    ),
                    &[dest_parent.to_path_buf()],
                )
            })?,
        SourceLookup::Refused {
            reason,
            related,
            canonical_archive: _,
        } => {
            return Err(ArchiveError::binding(
                format!(
                    "destination archive for {} is unsafe ({reason})",
                    dest_parent.display()
                ),
                &related,
            ));
        }
    };
    if dest_archive != source_archive
        && let ArchiveLookup::Refused { reason, related } =
            pairs.for_archive(&dest_archive)
    {
        return Err(ArchiveError::binding(
            format!(
                "destination archive {} is unsafe ({reason})",
                dest_archive.display()
            ),
            &related,
        ));
    }
    let embed_route = vault_relative_link_target(&dest_archive, "archive")
        .map_err(|error| {
            ArchiveError::new(
                "archive_binding_conflict",
                format!(
                    "destination archive {} is not a vault-relative path ({error})",
                    dest_archive.display()
                ),
                Some("repair the archive pairing, then retry"),
            )
        })?;
    if dest_archive == source_archive {
        let source_contents =
            staged.notes.get(source_archive).ok_or_else(|| {
                ArchiveError::new(
                    "stale_snapshot",
                    format!(
                        "{} disappeared while the plan was being built",
                        source_archive.display()
                    ),
                    Some("the command will rescan and rebuild before writing"),
                )
            })?;
        let located =
            locate_closed_block(source_contents, source_archive, block_id)?;
        return Ok(ArchivePlan {
            postimages: BTreeMap::new(),
            moves: Vec::new(),
            dest_archive: dest_archive.clone(),
            source_archive: source_archive.to_path_buf(),
            dest_line: located.line_index + 1,
            block_id: block_id.to_string(),
            same_archive: true,
            embed_route,
        });
    }
    let _ = source_bound;
    transplant_between_archives(
        staged,
        source_archive,
        &dest_archive,
        dest_parent,
        block_id,
        embed_route,
    )
}

struct LocatedBlock {
    line_index: usize,
    end: usize,
    root_line: String,
    fragment: String,
    mark: char,
}

fn transplant_between_archives(
    staged: &VaultSnapshot,
    source_archive: &Path,
    dest_archive: &Path,
    dest_parent: &Path,
    block_id: &str,
    embed_route: String,
) -> Result<ArchivePlan, ArchiveError> {
    let source_contents =
        staged.notes.get(source_archive).ok_or_else(|| {
            ArchiveError::new(
                "stale_snapshot",
                format!(
                    "{} disappeared while the plan was being built",
                    source_archive.display()
                ),
                Some("the command will rescan and rebuild before writing"),
            )
        })?;
    let located =
        locate_closed_block(source_contents, source_archive, block_id)?;
    let dest_existing = staged.notes.get(dest_archive).cloned();
    let creating = dest_existing.is_none();
    let source_link = source_wiki_link(dest_parent).map_err(|error| {
        ArchiveError::new(
            "archive_binding_conflict",
            format!(
                "destination parent {} is not a vault-relative path ({error})",
                dest_parent.display()
            ),
            Some("choose an eligible root area, open project, or inbox"),
        )
    })?;
    let dest_base = match &dest_existing {
        Some(existing) => existing.clone(),
        None => archive_frontmatter(&located.fragment, &source_link),
    };

    let mut index_paths: BTreeSet<PathBuf> =
        staged.notes.keys().cloned().collect();
    index_paths.insert(dest_archive.to_path_buf());
    let note_index = NoteIndex::from_paths(index_paths);
    let dest_used: BTreeSet<String> =
        transplant::live_block_ids(&dest_base).into_iter().collect();
    let (fragments, _renames, id_map) = transplant::rename_fragments(
        std::slice::from_ref(&located.fragment),
        dest_archive,
        &dest_used,
        IdCollisionPolicy::Refuse,
    )
    .map_err(|error| match error {
        transplant::RenameError::Collision { block_id, .. } => ArchiveError::new(
            "block_id_collision",
            format!(
                "^{block_id} already exists in {}",
                dest_archive.display()
            ),
            Some("choose a destination whose archive does not already hold that block ID"),
        ),
    })?;
    let dest_target = vault_relative_link_target(dest_archive, "archive")
        .map_err(|error| {
            ArchiveError::new(
                "archive_binding_conflict",
                format!(
                "destination archive {} is not a vault-relative path ({error})",
                dest_archive.display()
            ),
                Some("repair the archive pairing, then retry"),
            )
        })?;
    let source_target = vault_relative_link_target(source_archive, "archive")
        .map_err(|error| {
        ArchiveError::new(
            "archive_binding_conflict",
            format!(
                "source archive {} is not a vault-relative path ({error})",
                source_archive.display()
            ),
            Some("repair the archive pairing, then retry"),
        )
    })?;
    let mut moved_targets = MovedBlockTargets::new();
    for (old_id, new_id) in &id_map {
        let old_dep = required_dependency_id(source_archive, old_id)?;
        let new_dep = required_dependency_id(dest_archive, new_id)?;
        moved_targets.insert(
            (source_archive.to_path_buf(), old_id.clone()),
            MovedBlockTarget {
                archive_target: dest_target.clone(),
                block_id: new_id.clone(),
                old_dependency_id: old_dep,
                new_dependency_id: new_dep,
            },
        );
    }
    let ranges = [transplant::LineRange {
        start: located.line_index,
        end: located.end,
    }];
    let moved_old_ids: BTreeSet<String> = id_map.keys().cloned().collect();
    let stayed_source_ids: BTreeSet<String> = transplant::live_block_ids(
        &transplant::remove_line_ranges(source_contents, &ranges),
    )
    .into_iter()
    .filter(|id| !moved_old_ids.contains(id))
    .collect();

    let mut fragment_link_count = 0;
    let mut fragment_dep_count = 0;
    let mut repaired_fragments = Vec::new();
    for fragment in &fragments {
        let repaired = transplant::repair_moved_fragment(
            fragment,
            source_archive,
            &source_target,
            &note_index,
            &moved_targets,
            &stayed_source_ids,
            &id_map,
        );
        fragment_link_count += repaired.link_count;
        fragment_dep_count += repaired.dependency_count;
        repaired_fragments.push(repaired.contents);
    }
    let dest_existing_repair = collect_done::repair_links_in_note_with(
        &dest_base,
        dest_archive,
        &note_index,
        &moved_targets,
        true,
    );
    let dest_owned = rewrite_owned_moved_links(
        &dest_existing_repair.contents,
        dest_archive,
        &note_index,
        &moved_targets,
    )
    .map_err(|error| {
        ArchiveError::new(
            "invalid_reference_projection",
            format!("{}: {error}", dest_archive.display()),
            Some("repair owned fields in the destination archive, then retry"),
        )
    })?;
    let dest_repaired = carry_rewrite_digests(
        &dest_base,
        &dest_owned.contents,
        canonical_subject(&dest_archive.to_string_lossy()),
    )
    .map_err(|error| {
        ArchiveError::new(
            "invalid_reference_projection",
            format!("{}: {error}", dest_archive.display()),
            Some("repair owned fields in the destination archive, then retry"),
        )
    })?;

    let month = close_month_heading(&located.root_line);
    let ending = if dest_repaired.contains("\r\n")
        || located.fragment.contains("\r\n")
    {
        "\r\n"
    } else {
        "\n"
    };
    let mut month_append = format!("## {month}{ending}{ending}");
    for fragment in &repaired_fragments {
        month_append.push_str(fragment);
        if !fragment.ends_with('\n') {
            month_append.push_str(ending);
        }
    }
    let mut dest_with_insert = dest_repaired;
    append_archive_blocks(&mut dest_with_insert, &month_append);

    let source_without =
        transplant::remove_line_ranges(source_contents, &ranges);
    let source_trimmed =
        task_move::trim_emptied_month_headings(&source_without);
    let source_postimages =
        BTreeMap::from([(source_archive.to_path_buf(), source_trimmed)]);
    let mut repair_counts: BTreeMap<PathBuf, (usize, usize)> = BTreeMap::new();
    add_repair(
        &mut repair_counts,
        dest_archive.to_path_buf(),
        dest_existing_repair.link_count
            + dest_owned.link_count
            + fragment_link_count,
        dest_existing_repair.dependency_metadata_count + fragment_dep_count,
    );
    let originals = staged.notes.clone();
    let _ = creating;
    let repaired = transplant::repair_vault_postimages(
        &originals,
        &source_postimages,
        dest_archive,
        dest_with_insert,
        &note_index,
        &moved_targets,
        repair_counts,
    );
    let mut transplanted = transplant::finish_transplant(
        repaired,
        repaired_fragments,
        Vec::new(),
        Vec::new(),
    );
    transplant::repair_owned_postimages(
        &originals,
        &mut transplanted.postimages,
        &mut transplanted.repaired_files,
        &note_index,
        &moved_targets,
        std::slice::from_ref(&dest_archive.to_path_buf()),
    )
    .map_err(|error| {
        ArchiveError::new(
            "invalid_reference_projection",
            format!("{}: {}", error.path.display(), error.detail),
            Some("repair owned fields, then retry"),
        )
    })?;

    let dest_postimage = transplanted
        .postimages
        .get(dest_archive)
        .cloned()
        .ok_or_else(|| {
            ArchiveError::new(
                "move_plan_incomplete",
                format!(
                    "archive transplant lost destination {}",
                    dest_archive.display()
                ),
                None,
            )
        })?;
    let final_id = id_map
        .get(block_id)
        .cloned()
        .unwrap_or_else(|| block_id.to_string());
    let dest_line = line_number_for_block_id(&dest_postimage, &final_id)
        .ok_or_else(|| {
            ArchiveError::new(
                "move_plan_incomplete",
                format!(
                    "archive transplant lost ^{final_id} in {}",
                    dest_archive.display()
                ),
                None,
            )
        })?;

    if let Some(parent_contents) = staged.notes.get(dest_parent) {
        let archive_link = archive_wiki_link(dest_archive).map_err(|error| {
            ArchiveError::new(
                "archive_binding_conflict",
                format!(
                    "destination archive {} is not a vault-relative path ({error})",
                    dest_archive.display()
                ),
                Some("repair the archive pairing, then retry"),
            )
        })?;
        let updated = ensure_source_done_tasks_frontmatter(
            parent_contents,
            &archive_link,
        );
        if updated != *parent_contents {
            transplanted
                .postimages
                .insert(dest_parent.to_path_buf(), updated);
        }
    }

    let new_dep = id_map
        .get(block_id)
        .and_then(|id| dependency_id(dest_archive, id).ok());
    let old_dep = dependency_id(source_archive, block_id).ok();
    let moves = vec![MoveRecord {
        source_path: source_archive.to_path_buf(),
        dest_path: dest_archive.to_path_buf(),
        source_line: located.line_index + 1,
        dest_line,
        title: located.root_line.clone(),
        old_block_id: Some(block_id.to_string()),
        new_block_id: Some(final_id.clone()),
        old_dependency_id: old_dep,
        new_dependency_id: new_dep,
        destination_section: Some(month),
        status_symbol: located.mark,
        written_type: None,
    }];

    Ok(ArchivePlan {
        postimages: transplanted.postimages,
        moves,
        dest_archive: dest_archive.to_path_buf(),
        source_archive: source_archive.to_path_buf(),
        dest_line,
        block_id: final_id,
        same_archive: false,
        embed_route,
    })
}

fn locate_closed_block(
    contents: &str,
    source_archive: &Path,
    block_id: &str,
) -> Result<LocatedBlock, ArchiveError> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let matches: Vec<usize> = logical
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            (trailing_block_id_in_line(line).as_deref() == Some(block_id))
                .then_some(index)
        })
        .collect();
    match matches.as_slice() {
        [] => Err(ArchiveError::new(
            "unresolved_ref_task",
            format!(
                "reading task ^{block_id} was not found in {}",
                source_archive.display()
            ),
            Some("repair the reference/task projection before reparenting"),
        )),
        [line_index] => {
            let root_line = logical[*line_index].to_string();
            if !has_task_tag(&root_line) {
                return Err(ArchiveError::new(
                    "unresolved_ref_task",
                    format!(
                        "^{block_id} in {} is not a #task root",
                        source_archive.display()
                    ),
                    Some("repair the reference/task projection before reparenting"),
                ));
            }
            let mark = ref_tasks::task_mark(&root_line).ok_or_else(|| {
                ArchiveError::new(
                    "unresolved_ref_task",
                    format!(
                        "^{block_id} in {} has no task checkbox",
                        source_archive.display()
                    ),
                    Some("repair the reference/task projection before reparenting"),
                )
            })?;
            if is_open_mark(mark) {
                return Err(ArchiveError::new(
                    "open_archived_task",
                    format!(
                        "reading task ^{block_id} in {} is open; archived reparent moves only closed roots",
                        source_archive.display()
                    ),
                    Some("close the task, or restore it with bob task restore, before reparenting"),
                ));
            }
            let indent = leading_indent_len(&root_line);
            let end = task_block_end(&lines, *line_index, indent);
            let fragment = transplant::cut_line_range(
                contents,
                &transplant::LineRange {
                    start: *line_index,
                    end,
                },
            )
            .ok_or_else(|| {
                ArchiveError::new(
                    "unresolved_ref_task",
                    format!(
                        "reading task ^{block_id} is not a complete block in {}",
                        source_archive.display()
                    ),
                    Some("repair the reference/task projection before reparenting"),
                )
            })?;
            refuse_open_task_descendants(&fragment, source_archive, block_id)?;
            Ok(LocatedBlock {
                line_index: *line_index,
                end,
                root_line,
                fragment,
                mark,
            })
        }
        _ => Err(ArchiveError::new(
            "unresolved_ref_task",
            format!(
                "^{block_id} is ambiguous in {} ({} anchors)",
                source_archive.display(),
                matches.len()
            ),
            Some("make the archived block ID unique, then retry"),
        )),
    }
}

fn refuse_open_task_descendants(
    fragment: &str,
    source_archive: &Path,
    block_id: &str,
) -> Result<(), ArchiveError> {
    for (index, line) in fragment.lines().enumerate().skip(1) {
        if !has_task_tag(line) {
            continue;
        }
        let Some(mark) = ref_tasks::task_mark(line) else {
            continue;
        };
        if is_open_mark(mark) {
            return Err(ArchiveError::new(
                "open_archived_task",
                format!(
                    "closed reading task ^{block_id} in {} has an open #task descendant (line {})",
                    source_archive.display(),
                    index + 1
                ),
                Some("close or restore the open descendant before reparenting"),
            ));
        }
    }
    Ok(())
}

fn close_month_heading(root_line: &str) -> String {
    ref_tasks::close_date(root_line)
        .and_then(|date| NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok())
        .map(|date| date.format("%Y-%m").to_string())
        .unwrap_or_else(|| "Undated".to_string())
}

fn required_dependency_id(
    path: &Path,
    block_id: &str,
) -> Result<String, ArchiveError> {
    dependency_id(path, block_id).map_err(|error| {
        ArchiveError::new(
            "unresolved_ref_task",
            format!(
                "^{block_id} in {} has an unrepresentable dependency identity ({error})",
                path.display()
            ),
            Some("repair the block ID, then retry"),
        )
    })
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

fn line_number_for_block_id(contents: &str, block_id: &str) -> Option<usize> {
    contents
        .lines()
        .position(|line| {
            trailing_block_id_in_line(line).as_deref() == Some(block_id)
        })
        .map(|index| index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(notes: &[(&str, &str)]) -> VaultSnapshot {
        VaultSnapshot::from_notes(
            notes
                .iter()
                .map(|(path, contents)| {
                    (PathBuf::from(path), (*contents).to_string())
                })
                .collect::<Vec<_>>(),
        )
    }

    fn source_archive() -> &'static str {
        "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n## 2026-10\n\n- [x] #task #ref [[ref/papers/archived]] [completion:: 2026-10-12] ^ref-archived\n"
    }

    fn dest_parent() -> &'static str {
        "---\ntype: \"[[area]]\"\ntitle: Bob\n---\n# Bob\n"
    }

    fn source_parent() -> &'static str {
        "---\ntype: \"[[area]]\"\ntitle: Sase\ndone_tasks: \"[[done/sase_done]]\"\n---\n# Sase\n"
    }

    #[test]
    fn moves_a_closed_block_into_a_new_archive_month() {
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent()),
            ("done/sase_done.md", source_archive()),
            (
                "ref/papers/archived.md",
                "---\nparent: \"[[sase]]\"\n---\n# Archived\n\n![[done/sase_done#^ref-archived]]\n",
            ),
        ]);
        let plan = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect("plan");
        assert!(!plan.same_archive);
        assert_eq!(plan.dest_archive, PathBuf::from("done/bob_done.md"));
        assert_eq!(plan.embed_route, "done/bob_done");
        let dest = plan.postimages.get(&plan.dest_archive).expect("dest");
        assert!(dest.contains("parent: \"[[bob]]\""), "{dest}");
        assert!(dest.contains("type: \"[[done]]\""), "{dest}");
        assert!(dest.contains("## 2026-10"), "{dest}");
        assert!(dest.contains("^ref-archived"), "{dest}");
        let source = plan
            .postimages
            .get(Path::new("done/sase_done.md"))
            .expect("source");
        assert!(!source.contains("^ref-archived"), "{source}");
        assert!(!source.contains("## 2026-10"), "{source}");
        let parent = plan.postimages.get(Path::new("bob.md")).expect("parent");
        assert!(
            parent.contains("done_tasks: \"[[done/bob_done]]\""),
            "{parent}"
        );
    }

    #[test]
    fn same_archive_is_a_validated_noop() {
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("done/sase_done.md", source_archive()),
        ]);
        let plan = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("sase.md"),
        )
        .expect("plan");
        assert!(plan.same_archive);
        assert!(plan.postimages.is_empty());
        assert!(plan.moves.is_empty());
        assert_eq!(plan.embed_route, "done/sase_done");
    }

    #[test]
    fn undated_roots_file_under_undated() {
        let archive = "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n- [x] #task #ref [[ref/papers/archived]] ^ref-archived\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent()),
            ("done/sase_done.md", archive),
        ]);
        let plan = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect("plan");
        let dest = plan.postimages.get(&plan.dest_archive).expect("dest");
        assert!(dest.contains("## Undated"), "{dest}");
        assert!(dest.contains("^ref-archived"), "{dest}");
    }

    #[test]
    fn cancelled_roots_move_closed() {
        let archive = "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n## 2026-09\n\n- [-] #task #ref [[ref/papers/archived]] [cancelled:: 2026-09-01] ^ref-archived\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent()),
            ("done/sase_done.md", archive),
        ]);
        let plan = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect("plan");
        let dest = plan.postimages.get(&plan.dest_archive).expect("dest");
        let line = dest
            .lines()
            .find(|line| line.contains("^ref-archived"))
            .expect("line");
        assert!(line.starts_with("- [-]"), "{line}");
        assert!(line.contains("[cancelled:: 2026-09-01]"), "{line}");
        assert!(dest.contains("## 2026-09"), "{dest}");
    }

    #[test]
    fn open_archived_root_is_refused() {
        let archive = "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n- [ ] #task #ref [[ref/papers/archived]] ^ref-archived\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent()),
            ("done/sase_done.md", archive),
        ]);
        let error = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect_err("open root");
        assert_eq!(error.code, "open_archived_task");
    }

    #[test]
    fn open_archived_subtask_is_refused() {
        let archive = "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n- [x] #task #ref [[ref/papers/archived]] [completion:: 2026-10-12] ^ref-archived\n\t- [ ] #task child ^child\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent()),
            ("done/sase_done.md", archive),
        ]);
        let error = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect_err("open child");
        assert_eq!(error.code, "open_archived_task");
    }

    #[test]
    fn existing_dest_inserts_without_rewriting_archive_parent() {
        let dest = "---\nparent: \"[[bob]]\"\ntype: \"[[done]]\"\n---\n\n## 2026-01\n\n- [x] #task already here ^old-task\n";
        let dest_parent = "---\ntype: \"[[area]]\"\ntitle: Bob\ndone_tasks: \"[[done/bob_done]]\"\n---\n# Bob\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            ("bob.md", dest_parent),
            ("done/sase_done.md", source_archive()),
            ("done/bob_done.md", dest),
        ]);
        let plan = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect("plan");
        let dest_note = plan.postimages.get(&plan.dest_archive).expect("dest");
        assert!(dest_note.contains("parent: \"[[bob]]\""), "{dest_note}");
        assert!(dest_note.contains("type: \"[[done]]\""), "{dest_note}");
        assert!(dest_note.contains("## 2026-01"), "{dest_note}");
        assert!(dest_note.contains("^old-task"), "{dest_note}");
        assert!(dest_note.contains("## 2026-10"), "{dest_note}");
        assert!(dest_note.contains("^ref-archived"), "{dest_note}");
        assert_eq!(
            plan.postimages.get(Path::new("bob.md")),
            None,
            "existing dest parent already names its archive"
        );
    }

    #[test]
    fn destination_id_collision_is_refused() {
        let dest = "---\nparent: \"[[bob]]\"\ntype: \"[[done]]\"\n---\n\n## 2026-01\n\n- [x] #task already here ^ref-archived\n";
        let staged = snap(&[
            ("sase.md", source_parent()),
            (
                "bob.md",
                "---\ntype: \"[[area]]\"\ntitle: Bob\ndone_tasks: \"[[done/bob_done]]\"\n---\n# Bob\n",
            ),
            ("done/sase_done.md", source_archive()),
            ("done/bob_done.md", dest),
        ]);
        let error = plan_archive_transplant(
            &staged,
            Path::new("done/sase_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect_err("collision");
        assert_eq!(error.code, "block_id_collision");
    }

    #[test]
    fn orphan_source_archive_is_a_binding_conflict() {
        let staged = snap(&[
            ("bob.md", dest_parent()),
            (
                "done/orphan_done.md",
                "---\ntype: \"[[done]]\"\n---\n\n- [x] #task #ref [[ref/papers/archived]] [completion:: 2026-10-12] ^ref-archived\n",
            ),
        ]);
        let error = plan_archive_transplant(
            &staged,
            Path::new("done/orphan_done.md"),
            "ref-archived",
            Path::new("bob.md"),
        )
        .expect_err("orphan");
        assert_eq!(error.code, "archive_binding_conflict");
    }
}
