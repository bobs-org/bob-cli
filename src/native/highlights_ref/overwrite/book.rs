//! Read-only classic book-promotion overlay for overwrite preflight.
//!
//! Plans the transplant of a classic `^ref-*` reading task onto
//! `book_<stem>.md#^prj`, vault-wide link repair, the parent Projects
//! catalog, and the reference embed/`parent:`/`source_chapters:`/`## Chapters`
//! changes. The overlay is an optional field on [`super::OverwritePreflight`];
//! it does not write. CLI enablement stays gated until the routes phase.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use super::super::{
    parse_note, Config, FrontmatterEntry, MarkerValue, ParsedNote,
    FIELD_PARENT, FIELD_SOURCE_CHAPTERS,
};
use super::{
    collect_preimages, task_subtree_end, FilePreimage, OverwriteRefusal,
    OverwriteRequest, TaskFingerprint,
};
use crate::native::block_ids_in_use::BlockIdsInUse;
use crate::native::books::{
    facts::{derive_book_status, load_book_facts_from_contents, BookDerived},
    plan::{
        book_chapters_span, book_project_basename, plan_book_birth,
        plan_parent_catalog_for_birth, status_mark, BookBirthPlanInput,
    },
    store::plan_chapters_store,
    BookBirthRequest, BookBirthSelection, BookOutline,
};
use crate::native::capture::{line_spans, list_item_body, LineSpan};
use crate::native::capture_drawers::{
    drawer_body_title, drawer_for_heading, drawer_key, heading_for_drawer,
    DrawerTitleRefusal,
};
use crate::native::capture_language::split_leading_checkbox;
use crate::native::collect_done::{
    self, vault_relative_link_target, MovedBlockTarget, MovedBlockTargets,
};
use crate::native::config as bob_config;
use crate::native::env as bob_env;
use crate::native::markdown;
use crate::native::note_stamp::strip_note_stamp;
use crate::native::note_tasks;
use crate::native::parent_notes::{self, ParentError};
use crate::native::projects::edits::task_metadata_insertion_offset;
use crate::native::ref_tasks::{
    has_ref_token, managed_embed_line, sanitize_title_alias,
    strip_blockquote_prefix, task_mark,
};
use crate::native::task_anatomy::{task_anatomy, AnatomyRole};
use crate::native::task_answer::answer_as_note;
use crate::native::task_block_layout::{
    canonicalize_new_task_block, NOTES_KEY, NOTES_SECTION_TITLE,
};
use crate::native::task_fields::all_inline_fields;
use crate::native::task_move::{
    transplant::{
        self, cut_line_range, live_block_ids, remove_line_ranges,
        rename_fragments, repair_moved_fragment, repair_owned_postimages,
        repair_vault_postimages, LineRange,
    },
    IdCollisionPolicy,
};
use crate::native::vault_links::NoteIndex;

/// How this overwrite mutates an existing book-shaped reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BookOverwriteMode {
    ClassicPromotion,
    /// All existing chapters are provably untouched: replace only the
    /// chapter task blocks with the fresh confident outline.
    ReconcileUntouched,
    /// Existing progress or authorship is preserved byte-for-byte: keep
    /// every chapter task while still publishing the fresh immutable
    /// `chapters.json` and re-projecting the reference catalog.
    ReconcileProtected,
}

/// One planned link rewrite, recorded for previews and locked replans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkRewrite {
    pub(crate) path: PathBuf,
    pub(crate) old_target: String,
    pub(crate) new_target: String,
}

/// Where the classic transplant's consumer links start and end.
struct RewriteSources<'a> {
    source_path: &'a Path,
    /// The source parent with the moved subtree already cut, so links that
    /// travel inside the transplant are not listed as consumers.
    parent_after_cut: &'a str,
    /// The new project: its carried links move with the transplant.
    dest_path: &'a Path,
    source_target: &'a str,
}

/// Preview records from the canonical link repair, one moved identity at a
/// time: every changed consumer file that links to a moved block, with its
/// before/after target, plus derived dependency-token rewrites. Fenced and
/// inline code are never consumers, so literal examples are never listed.
fn build_link_rewrites(
    originals: &BTreeMap<PathBuf, String>,
    postimages: &BTreeMap<PathBuf, String>,
    sources: &RewriteSources<'_>,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
) -> Vec<LinkRewrite> {
    let mut rewrites: BTreeSet<(PathBuf, String, String)> = BTreeSet::new();
    for path in postimages.keys() {
        if path == sources.dest_path {
            continue;
        }
        let base = if path == sources.source_path {
            sources.parent_after_cut
        } else if let Some(original) = originals.get(path) {
            original.as_str()
        } else {
            continue;
        };
        for (key, target) in moved_targets {
            let single =
                MovedBlockTargets::from([(key.clone(), target.clone())]);
            let probed = collect_done::repair_links_in_note_with(
                base, path, note_index, &single, true,
            );
            if probed.link_count > 0 {
                rewrites.insert((
                    path.clone(),
                    format!("{}#^{}", sources.source_target, key.1),
                    format!("{}#^{}", target.archive_target, target.block_id),
                ));
            }
            if probed.dependency_metadata_count > 0 {
                rewrites.insert((
                    path.clone(),
                    target.old_dependency_id.clone(),
                    target.new_dependency_id.clone(),
                ));
            }
        }
    }
    rewrites
        .into_iter()
        .map(|(path, old_target, new_target)| LinkRewrite {
            path,
            old_target,
            new_target,
        })
        .collect()
}

/// Read-only promotion overlay carried on [`super::OverwritePreflight`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookOverwriteOverlay {
    pub(crate) mode: BookOverwriteMode,
    pub(crate) source_owner: String,
    pub(crate) final_owner: String,
    pub(crate) source_path: PathBuf,
    pub(crate) destination_path: PathBuf,
    pub(crate) reference_path: PathBuf,
    pub(crate) chapters_path: PathBuf,
    pub(crate) reference_stem: String,
    pub(crate) outline: BookOutline,
    /// Pointer the reference should expose after overwrite.
    pub(crate) reference_chapters_pointer: Option<String>,
    pub(crate) chapters_pointer: Option<String>,
    pub(crate) chapters_bytes: Option<Vec<u8>>,
    pub(crate) created_timestamp: String,
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) created_paths: Vec<PathBuf>,
    pub(crate) touched_paths: Vec<PathBuf>,
    /// Read-only store inputs whose bytes affect protected reconciliation.
    pub(crate) read_paths: Vec<PathBuf>,
    pub(crate) preimages: Vec<FilePreimage>,
    pub(crate) link_rewrites: Vec<LinkRewrite>,
    pub(crate) warnings: Vec<String>,
    /// Stable outline-versus-tasks diff for the routes preview
    /// (`added`/`removed`/`renamed`/`reordered` lines).
    pub(crate) outline_diff: Vec<String>,
    pub(crate) expected_subtree: String,
}

impl BookOverwriteOverlay {
    /// Route written to the promoted reading's final residence projection.
    pub(crate) fn final_parent_route(&self) -> &str {
        self.final_owner
            .split_once("#^")
            .map_or(self.final_owner.as_str(), |(path, _)| path)
    }
}

/// Carry the planned book residence onto overwrite's freshly rendered
/// reference note. The capture skeleton owns the new highlights body and
/// metadata; the promotion overlay owns only the reference parent,
/// source-chapter pointer, managed project embed, and chapter catalog.
pub(super) fn apply_reference_projection(
    fresh: &str,
    overlay: &BookOverwriteOverlay,
) -> Result<String, String> {
    let planned = overlay.postimages.get(&overlay.reference_path);
    if overlay.mode == BookOverwriteMode::ClassicPromotion && planned.is_none()
    {
        return Err(
            "book promotion is missing its reference postimage".to_string()
        );
    }
    let book_stem = overlay
        .destination_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| {
            format!(
                "book project {} has no stem",
                overlay.destination_path.display()
            )
        })?;
    if let Some(planned) = planned {
        let planned_note = parse_note(planned);
        let mut fresh_note = parse_note(fresh);
        for key in [FIELD_PARENT, FIELD_SOURCE_CHAPTERS] {
            let entry = planned_note
                .frontmatter
                .iter()
                .find(|entry| entry.key.as_deref() == Some(key))
                .cloned();
            if let Some(entry) = entry {
                if let Some(existing) = fresh_note
                    .frontmatter
                    .iter_mut()
                    .find(|existing| existing.key.as_deref() == Some(key))
                {
                    *existing = entry;
                } else {
                    fresh_note.frontmatter.push(entry);
                }
            } else {
                fresh_note
                    .frontmatter
                    .retain(|existing| existing.key.as_deref() != Some(key));
            }
        }

        let (_, planned_body) = super::super::split_frontmatter(planned)
            .unwrap_or_else(|| (Vec::new(), planned.clone()));
        let chapters_region =
            crate::native::books::plan::book_chapters_span(&planned_body)
                .map(|(start, end)| {
                    planned_body
                        .split_inclusive('\n')
                        .skip(start)
                        .take(end - start + 1)
                        .collect::<String>()
                })
                .unwrap_or_default();
        fresh_note.body = apply_ref_body_overlay(
            &fresh_note.body,
            overlay.final_parent_route(),
            &chapters_region,
        );
        return Ok(fresh_note.render_original());
    }
    // Identical-rerun reconciliation omits an unchanged reference postimage.
    // Execute still writes a freshly rendered skeleton, so re-apply the
    // overlay-owned parent, chapter-store pointer, embed, and catalog.
    let chapters_region =
        crate::native::books::plan::render_book_chapters_region(
            book_stem,
            &overlay.outline,
        );
    Ok(apply_ref_note_overlay(
        fresh,
        book_stem,
        &chapters_region,
        overlay.reference_chapters_pointer.as_deref(),
        overlay.reference_chapters_pointer.is_none(),
    ))
}

/// Inputs the overlay planner needs from overwrite preflight.
pub(super) struct OverlayInput<'a> {
    pub(super) stem: &'a str,
    /// Title the planned reference will carry (replacement, explicit, or
    /// unchanged existing title).
    pub(super) title: &'a str,
    /// Title the live reference carries before overwrite. A difference from
    /// `title` is a real title change for ordinary alias semantics.
    pub(super) existing_title: &'a str,
    pub(super) ref_type: &'a str,
    pub(super) note_path: &'a str,
    pub(super) note_contents: &'a str,
    pub(super) task: &'a TaskFingerprint,
    pub(super) status: &'a str,
    pub(super) planned_date: &'a str,
}

/// Plan a classic-promotion overlay, or `Ok(None)` when overwrite should
/// keep the existing (non-promotion) path.
pub(super) fn plan_overlay(
    config: &Config,
    input: &OverlayInput<'_>,
    request: &OverwriteRequest,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let Some(birth_request) = request.book_birth.as_ref() else {
        return Ok(None);
    };
    if !input.ref_type.eq_ignore_ascii_case("books") {
        return Ok(None);
    }
    birth_request.validate().map_err(|error| {
        refusal(
            "book_outline",
            error,
            Some("fix the authored outline and retry"),
        )
    })?;

    let notes = load_markdown(config)?;
    let note_path = PathBuf::from(input.note_path);
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let dest_rel = PathBuf::from(book_project_basename(input.stem));
    let occupancy =
        classify_occupancy(input, &notes, &index, &note_path, &dest_rel)?;

    let selection = request
        .book_selection
        .clone()
        .unwrap_or_else(|| selection_for(birth_request));

    match (&selection, occupancy) {
        (BookBirthSelection::WholeBook, Occupancy::MatchingPrj) => {
            Err(refusal(
                "whole_book_conversion",
                format!(
                    "cannot convert the chaptered book project {} back to a classic whole-book reading",
                    dest_rel.display()
                ),
                Some(
                    "overwrite a chaptered book without -W; this path does not provide project-to-classic conversion",
                ),
            ))
        }
        (BookBirthSelection::WholeBook, Occupancy::Classic) => Ok(None),
        (_, Occupancy::MatchingPrj) => {
            if let Some(explicit) = request.explicit_status.as_deref() {
                let existing = notes.get(&dest_rel).cloned().unwrap_or_default();
                // The postimage keeps every chapter mark; overriding the
                // owner with the explicit would still derive from those
                // chapters, so derive from the existing with the explicit
                // owner applied.
                if let Some(mut facts) =
                    load_book_facts_from_contents(
                        &config.bob_dir,
                        &dest_rel.to_string_lossy(),
                        &existing,
                        input.stem,
                        None,
                    )
                {
                    if let Ok(mark) =
                        super::execute::status_to_mark(explicit)
                    {
                        facts.prj_mark = mark;
                    }
                    refuse_derived_mismatch(
                        explicit,
                        derive_book_status(&facts).as_ref(),
                    )?;
                }
            }
            plan_reconciliation(config, input, request, &selection, notes)
        }
        (_, Occupancy::Classic) => {
            plan_classic_promotion(config, input, request, &selection, notes)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Occupancy {
    Classic,
    MatchingPrj,
}

fn classify_occupancy(
    input: &OverlayInput<'_>,
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
    note_path: &Path,
    dest_rel: &Path,
) -> Result<Occupancy, OverwriteRefusal> {
    let claimants = open_claimants(notes, index, note_path, input.stem);
    if claimants.len() > 1 {
        return Err(refusal(
            "multiple_open_ref_tasks",
            format!(
                "multiple open reading tasks claim {}; refusing a second owner",
                input.stem
            ),
            Some("restore or resolve the existing reading task before overwriting"),
        ));
    }

    let task_is_dest_owner = input.task.block_id.as_deref() == Some("prj")
        && Path::new(&input.task.path) == dest_rel
        && owner_line_claims_reference(
            &input.task.line,
            Path::new(&input.task.path),
            note_path,
            index,
        );

    if task_is_dest_owner {
        return Ok(Occupancy::MatchingPrj);
    }

    if let Some(existing) = notes.get(dest_rel) {
        if owner_claims_reference(existing, dest_rel, note_path, index) {
            return Err(refusal(
                "multiple_open_ref_tasks",
                format!(
                    "multiple open reading tasks claim {}; refusing a second owner",
                    input.stem
                ),
                Some("restore or resolve the existing reading task before overwriting"),
            ));
        }
        return Err(refusal(
            "parent_mismatch",
            format!(
                "cannot create a book project at {}: the path is already occupied",
                dest_rel.display()
            ),
            Some("choose a free book project path or adopt the existing owner"),
        ));
    }

    Ok(Occupancy::Classic)
}

#[allow(clippy::too_many_lines)]
fn plan_classic_promotion(
    config: &Config,
    input: &OverlayInput<'_>,
    request: &OverwriteRequest,
    selection: &BookBirthSelection,
    mut notes: BTreeMap<PathBuf, String>,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let source_path = PathBuf::from(&input.task.path);
    let source_contents =
        notes.get(&source_path).cloned().ok_or_else(|| {
            refusal(
                "open_ref_without_task",
                format!("could not read reading task {}", input.task.path),
                Some("restore the existing reading task before overwriting"),
            )
        })?;
    if !notes.contains_key(&PathBuf::from(input.note_path)) {
        notes.insert(
            PathBuf::from(input.note_path),
            input.note_contents.to_string(),
        );
    }

    let parent_route = route_for_path(&input.task.path);
    let parent = parent_notes::resolve_parent(&config.bob_dir, &parent_route)
        .map_err(|error| parent_refusal(&parent_route, &error))?;

    let effective = selection.effective_outline().ok_or_else(|| {
        refusal(
            "book_outline",
            "book birth is missing an effective outline",
            Some("retry with -c FILE once an outline is available"),
        )
    })?;
    let (chapters_pointer, chapters_bytes) =
        plan_chapters_store(input.stem, &effective).map_err(|error| {
            refusal(
                "book_outline",
                error,
                Some("retry with a valid chapter outline"),
            )
        })?;
    let chapters_path = PathBuf::from(&chapters_pointer);
    let chapters_absolute = config.bob_dir.join(&chapters_path);
    match fs::read(&chapters_absolute) {
        Ok(existing) if existing != chapters_bytes => {
            return Err(refusal(
                "parent_mismatch",
                format!(
                    "chapter store {} already contains different bytes",
                    chapters_path.display()
                ),
                Some("preserve the existing immutable outline and retry with a new source"),
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(refusal(
                "not_in_sync",
                format!(
                    "could not inspect chapter store {}: {error}",
                    chapters_path.display()
                ),
                Some("check vault file access and retry"),
            ));
        }
    }

    let planned_day = NaiveDate::parse_from_str(input.planned_date, "%Y-%m-%d")
        .map_err(|error| {
            refusal(
                "book_outline",
                format!("invalid planned overwrite date: {error}"),
                Some("retry the overwrite with a valid capture date"),
            )
        })?;
    let created_date = owner_created_date(&input.task.line)
        .unwrap_or_else(|| input.planned_date.to_string());
    let created_timestamp =
        request.book_created_timestamp.clone().unwrap_or_else(|| {
            crate::native::capture_project_note::format_created_timestamp(
                bob_env::current_datetime(),
                bob_env::configured_timezone(),
            )
        });
    let status = request.explicit_status.as_deref().unwrap_or(input.status);
    let terminal = matches!(status, "read" | "abandoned");
    let ancestor_blocked = ancestor_is_blocked(&config.bob_dir, &parent.route);
    let reading = reading_type();
    let birth_input = BookBirthPlanInput {
        reference_stem: input.stem,
        reference_title: input.title,
        status,
        parent_route: &parent.route,
        reading_type: &reading,
        created_date: &created_date,
        created_timestamp: &created_timestamp,
        // Promotion rebuilds a classic reading task's book from its old
        // `created`: a reconstruction, never a witnessed birth.
        birth_minute: None,
        ancestor_blocked,
        terminal,
        effective_outline: &effective,
        source_chapters_pointer: Some(chapters_pointer.as_str()),
    };
    let birth_plan = plan_book_birth(&birth_input).map_err(|error| {
        refusal(
            "parent_mismatch",
            error,
            Some("choose an open area or project parent"),
        )
    })?;
    if let Some(explicit) = request.explicit_status.as_deref() {
        let fallback: Vec<String> = effective
            .entries
            .iter()
            .filter(|entry| {
                entry.role
                    == crate::native::books::outline::ChapterRole::Chapter
            })
            .filter_map(|entry| entry.block_id.clone())
            .collect();
        if let Some(facts) = load_book_facts_from_contents(
            &config.bob_dir,
            &birth_plan.project_basename,
            &birth_plan.project_contents,
            input.stem,
            Some(&fallback),
        ) {
            refuse_derived_mismatch(
                explicit,
                derive_book_status(&facts).as_ref(),
            )?;
        }
    }

    let dest_path = birth_plan.project_path.clone();
    let dest_target = vault_relative_link_target(&dest_path, "destination")
        .map_err(|error| {
            refusal(
                "parent_mismatch",
                format!(
                    "book project {} is not a vault-relative path ({error})",
                    dest_path.display()
                ),
                Some("use a clean book project path"),
            )
        })?;
    let source_target = vault_relative_link_target(&source_path, "source")
        .map_err(|error| {
            refusal(
                "open_ref_without_task",
                format!(
                    "reading task {} is not a vault-relative path ({error})",
                    source_path.display()
                ),
                Some("restore the existing reading task before overwriting"),
            )
        })?;

    let source_lines: Vec<&str> = source_contents.lines().collect();
    let subtree_end = task_subtree_end(&source_lines, input.task.line_index);
    let range = LineRange {
        start: input.task.line_index,
        end: subtree_end,
    };
    let original_fragment = cut_line_range(&source_contents, &range)
        .ok_or_else(|| {
            refusal(
                "open_ref_without_task",
                format!("could not cut reading task {}", input.task.path),
                Some("restore the existing reading task before overwriting"),
            )
        })?;

    let hide = !birth_plan.chapters.is_empty();
    let mark = owner_mark(input.task.mark, request.explicit_status.as_deref());
    let rewritten = rewrite_owner_fragment(
        &original_fragment,
        mark,
        input.ref_type,
        input.stem,
        input.title,
        hide,
    )?;

    let dest_used: BlockIdsInUse = birth_plan
        .chapters
        .iter()
        .map(|chapter| chapter.block_id.as_str())
        .collect();
    let (fragments, _renames, id_map) = rename_fragments(
        &[rewritten],
        &dest_path,
        &dest_used,
        IdCollisionPolicy::Rename,
    )
    .map_err(|error| match error {
        transplant::RenameError::Collision { block_id, .. } => refusal(
            "parent_mismatch",
            format!("block id `{block_id}` collides at the book project"),
            Some("rename the colliding descendant and retry"),
        ),
    })?;
    let fragment = fragments.into_iter().next().ok_or_else(|| {
        refusal(
            "open_ref_without_task",
            "classic reading task produced an empty fragment",
            Some("restore the existing reading task before overwriting"),
        )
    })?;

    let old_owner_id = input
        .task
        .block_id
        .clone()
        .unwrap_or_else(|| "ref".to_string());
    let mut moved_targets = MovedBlockTargets::new();
    let mut id_map = id_map;
    id_map
        .entry(old_owner_id.clone())
        .or_insert_with(|| "prj".to_string());
    for (old_id, new_id) in &id_map {
        let old_dep = required_dependency_id(&source_path, old_id)?;
        let new_dep = required_dependency_id(&dest_path, new_id)?;
        moved_targets.insert(
            (source_path.clone(), old_id.clone()),
            MovedBlockTarget {
                archive_target: dest_target.clone(),
                block_id: new_id.clone(),
                old_dependency_id: old_dep,
                new_dependency_id: new_dep,
            },
        );
    }

    let parent_after_cut = remove_line_ranges(&source_contents, &[range]);
    let moved_old_ids: BTreeSet<String> = id_map.keys().cloned().collect();
    let stayed_source_ids: BTreeSet<String> = live_block_ids(&parent_after_cut)
        .into_iter()
        .filter(|id| !moved_old_ids.contains(id))
        .collect();

    let mut index_paths: Vec<PathBuf> = notes.keys().cloned().collect();
    if !index_paths.iter().any(|path| path == &dest_path) {
        index_paths.push(dest_path.clone());
    }
    let note_index = NoteIndex::from_paths(index_paths);

    let repaired_fragment = repair_moved_fragment(
        &fragment,
        &source_path,
        &source_target,
        &note_index,
        &moved_targets,
        &stayed_source_ids,
        &id_map,
    );

    // Link repair turns same-note `[[#^id]]` entries into cross-note
    // `[[parent#^id]]` ones, which changes their LINKED FROM sort rank;
    // re-sort so a later reconcile has nothing to canonicalize.
    let repaired_contents =
        canonicalize_linked_from_lines(&repaired_fragment.contents);
    let mapped = map_promoted_anatomy(&repaired_contents, &created_date)?;
    let dest_skeleton = replace_owner_with_fragment(
        &birth_plan.project_contents,
        &mapped.owner_fragment,
    )?;
    let mut dest_contents = assemble_promoted_project(&dest_skeleton, &mapped);
    let settled =
        crate::native::task_settle::SettleContext::for_vault(&config.bob_dir)
            .settle_written_note(&dest_path, &dest_contents);
    if settled.changed {
        dest_contents = settled.contents;
    }
    let expected_subtree = planned_project_owner_subtree(&dest_contents)?;

    let mut originals = notes.clone();
    originals.insert(source_path.clone(), source_contents.clone());
    let mut source_postimages = BTreeMap::new();
    source_postimages.insert(source_path.clone(), parent_after_cut.clone());

    let repaired = repair_vault_postimages(
        &originals,
        &source_postimages,
        &dest_path,
        dest_contents.clone(),
        &note_index,
        &moved_targets,
        BTreeMap::new(),
    );
    let mut postimages = repaired.postimages;
    let mut repaired_files = repaired.repaired_files;
    repair_owned_postimages(
        &originals,
        &mut postimages,
        &mut repaired_files,
        &note_index,
        &moved_targets,
        &[dest_path.clone()],
    )
    .map_err(|error| {
        refusal(
            "not_in_sync",
            format!(
                "could not repair owned links in {}: {}",
                error.path.display(),
                error.detail
            ),
            Some("check vault Markdown readability and retry"),
        )
    })?;

    postimages.insert(dest_path.clone(), dest_contents.clone());

    let parent_rel = PathBuf::from(format!("{}.md", parent.route));
    let parent_repaired =
        postimages.get(&parent_rel).cloned().unwrap_or_else(|| {
            originals
                .get(&parent_rel)
                .cloned()
                .unwrap_or_else(|| parent_after_cut.clone())
        });
    let mut catalog_notes = originals.clone();
    for (path, contents) in &postimages {
        catalog_notes.insert(path.clone(), contents.clone());
    }
    catalog_notes.insert(parent_rel.clone(), parent_repaired.clone());
    catalog_notes.insert(dest_path.clone(), dest_contents.clone());
    let catalog_index = NoteIndex::from_paths(catalog_notes.keys().cloned());
    let today = planned_day;
    match plan_parent_catalog_for_birth(
        &catalog_notes,
        &catalog_index,
        today,
        &parent.route,
        &dest_path,
        &dest_contents,
    ) {
        Ok(Some(stage)) => {
            postimages.insert(stage.host, stage.after);
        }
        Ok(None) => {
            if parent_repaired != source_contents || parent_rel != source_path {
                postimages.insert(parent_rel.clone(), parent_repaired);
            }
        }
        Err(error) => {
            return Err(refusal(
                "parent_mismatch",
                error,
                Some("repair the parent Projects catalog and retry"),
            ));
        }
    }

    let ref_path = PathBuf::from(input.note_path);
    let ref_base = postimages
        .get(&ref_path)
        .cloned()
        .unwrap_or_else(|| input.note_contents.to_string());
    let book_stem = dest_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(input.stem);
    let ref_contents = apply_ref_note_overlay(
        &ref_base,
        book_stem,
        &birth_plan.ref_chapters_region,
        birth_plan.ref_source_chapters.as_deref(),
        false,
    );
    postimages.insert(ref_path.clone(), ref_contents);
    // Settle every staged note, as `bob task move` does: the cut parent's
    // Tasks section needs its status groups and badge row recounted, so a
    // later reconcile plans nothing note-local.
    //
    // What this reads needs no guard of its own: an overwrite plans again
    // right before it writes, and refuses when the result differs.
    let _ = crate::native::task_settle::settle_plan_postimages(
        &config.bob_dir,
        &mut postimages,
    );

    postimages.retain(|path, contents| {
        originals.get(path).map(String::as_str) != Some(contents.as_str())
    });

    let mut created_paths = Vec::new();
    if !originals.contains_key(&dest_path) {
        created_paths.push(dest_path.clone());
    }
    let chapters_rel = PathBuf::from(&chapters_pointer);
    if !config.bob_dir.join(&chapters_rel).is_file() {
        created_paths.push(chapters_rel.clone());
    }

    let mut touched: BTreeSet<PathBuf> = postimages.keys().cloned().collect();
    touched.insert(dest_path.clone());
    touched.insert(source_path.clone());
    touched.insert(ref_path);
    touched.insert(chapters_rel);
    for path in &created_paths {
        touched.insert(path.clone());
    }

    // Preview records come from the canonical repair of each changed file,
    // so they name the consumer file and its before/after target. The owner
    // mapping itself is reported separately as `source_owner`/`final_owner`.
    let link_rewrites = build_link_rewrites(
        &originals,
        &postimages,
        &RewriteSources {
            source_path: &source_path,
            parent_after_cut: &parent_after_cut,
            dest_path: &dest_path,
            source_target: &source_target,
        },
        &note_index,
        &moved_targets,
    );

    let mut touched_paths: Vec<PathBuf> = touched.iter().cloned().collect();
    touched_paths.sort();
    created_paths.sort();
    let preimages = collect_preimages(config, &touched).map_err(|error| {
        refusal(
            "not_in_sync",
            error,
            Some("run bob ref scan -w on the Mac first"),
        )
    })?;

    let source_owner = format!("{source_target}#^{old_owner_id}");
    let final_owner = format!("{dest_target}#^prj");

    Ok(Some(BookOverwriteOverlay {
        mode: BookOverwriteMode::ClassicPromotion,
        source_owner,
        final_owner,
        source_path,
        destination_path: dest_path,
        reference_path: PathBuf::from(input.note_path),
        chapters_path,
        reference_stem: input.stem.to_string(),
        outline: effective,
        reference_chapters_pointer: Some(chapters_pointer.clone()),
        chapters_pointer: Some(chapters_pointer),
        chapters_bytes: Some(chapters_bytes),
        created_timestamp,
        postimages,
        created_paths,
        touched_paths,
        read_paths: Vec::new(),
        preimages,
        link_rewrites,
        warnings: birth_plan.warnings,
        outline_diff: Vec::new(),
        expected_subtree,
    }))
}

/// Plan a reconciliation overlay for an already-matching `book_<stem>.md`
/// owner. `Ok(None)` is unreachable here (the caller only routes
/// `MatchingPrj` here), but refusals still cover unsafe occupancy and
/// invalid outlines.
#[allow(clippy::too_many_lines)]
fn plan_reconciliation(
    config: &Config,
    input: &OverlayInput<'_>,
    request: &OverwriteRequest,
    selection: &BookBirthSelection,
    notes: BTreeMap<PathBuf, String>,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let dest_rel = PathBuf::from(book_project_basename(input.stem));
    let existing = notes.get(&dest_rel).cloned().ok_or_else(|| {
        refusal(
            "not_in_sync",
            format!(
                "book project {} is missing its ^prj owner",
                dest_rel.display()
            ),
            Some("restore the existing book project before overwriting"),
        )
    })?;
    let ref_path = PathBuf::from(input.note_path);
    let effective = selection.effective_outline().ok_or_else(|| {
        refusal(
            "book_outline",
            "book birth is missing an effective outline",
            Some("retry with -c FILE once an outline is available"),
        )
    })?;
    let (chapters_pointer, chapters_bytes) =
        plan_chapters_store(input.stem, &effective).map_err(|error| {
            refusal(
                "book_outline",
                error,
                Some("retry with a valid chapter outline"),
            )
        })?;
    let chapters_path = PathBuf::from(&chapters_pointer);

    // Old immutable baseline from the reference note's pointer.
    let old_pointer = parse_note(input.note_contents)
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
        .and_then(|entry| entry.value.clone())
        .and_then(|value| value.as_string().map(str::to_string));
    let old_outline = match old_pointer.as_deref() {
        Some(pointer) => {
            match crate::native::books::store::read_chapters_store(
                &config.bob_dir,
                input.stem,
                pointer,
            ) {
                Ok(outline) => Some(outline),
                Err(_) => None,
            }
        }
        None => None,
    };

    let parsed_existing = parse_note(&existing);
    let owner_mark = existing_owner_mark(&existing).unwrap_or(' ');
    let requested_status =
        request.explicit_status.as_deref().unwrap_or(input.status);
    let terminal_request = matches!(requested_status, "read" | "abandoned");
    let terminal_project =
        matches!(owner_mark, 'x' | 'X' | '-') || terminal_request;

    let chapters = parse_existing_chapters(&existing);
    let fresh_confident = effective.confident
        && !effective.entries.iter().any(|entry| {
            entry.role == crate::native::books::outline::ChapterRole::Chapter
                && entry.block_id.is_none()
        })
        && effective.entries.iter().any(|entry| {
            entry.role == crate::native::books::outline::ChapterRole::Chapter
        });

    let outline_diff =
        diff_outlines(old_outline.as_ref(), &effective, &chapters);
    // Canonical baseline for authored-change detection: the live project
    // owner date and reading type shape generated chapter lines.
    let baseline_created = existing_owner_created_date(&existing)
        .unwrap_or_else(|| input.planned_date.to_string());
    let baseline_reading =
        existing_reading_type(&parsed_existing).unwrap_or_else(reading_type);

    // Protected when the baseline cannot be verified.
    let mut protected_reason: Option<String> = None;
    if old_outline.is_none() {
        protected_reason = Some(
            "existing chapters have no readable chapters.json baseline; preserving progress"
                .to_string(),
        );
    } else if terminal_project {
        protected_reason = Some(
            "terminal book project preserves every chapter task byte-for-byte"
                .to_string(),
        );
    } else if !fresh_confident {
        // An existing project with chapters must not lose them merely
        // because automatic extraction failed. An empty project with no
        // confident source stays protected too (nothing to replace with).
        protected_reason = Some(
            "replacement outline has no confident chapters; preserving existing chapters"
                .to_string(),
        );
    } else if let Some(reason) =
        unproven_chapter_tasks(&existing, chapters.len())
    {
        protected_reason = Some(reason);
    } else if let Some(reason) = classify_protected(
        &chapters,
        old_outline.as_ref(),
        &baseline_reading,
        &baseline_created,
        &dest_rel,
    ) {
        protected_reason = Some(reason);
    } else if let Some(reason) = external_chapter_blocker(
        &notes,
        &dest_rel,
        &ref_path,
        old_outline.as_ref(),
        &effective,
    ) {
        protected_reason = Some(reason);
    }

    let created_timestamp = existing_created_timestamp(&parsed_existing)
        .or_else(|| request.book_created_timestamp.clone())
        .unwrap_or_else(|| {
            crate::native::capture_project_note::format_created_timestamp(
                crate::native::env::current_datetime(),
                crate::native::env::configured_timezone(),
            )
        });
    let created_date = existing_owner_created_date(&existing)
        .unwrap_or_else(|| input.planned_date.to_string());
    // An untouched overwrite regenerates the first chapter with the
    // minute it was born with: carried, never this run's clock.
    let carried_minute = chapters.first().and_then(|chapter| {
        first_chapter_birth_minute(&chapter.task_line, &created_date)
    });
    let parent_route = existing_parent_route(&parsed_existing)
        .unwrap_or_else(|| route_for_path(&input.task.path));
    let reading =
        existing_reading_type(&parsed_existing).unwrap_or_else(reading_type);

    let old_store_path = old_pointer
        .as_deref()
        .filter(|_| old_outline.is_some())
        .map(PathBuf::from);
    let mut overlay = if let Some(reason) = protected_reason {
        plan_protected_reconciliation(
            config,
            input,
            request,
            &notes,
            &existing,
            &parsed_existing,
            &effective,
            &chapters_pointer,
            &chapters_bytes,
            &chapters_path,
            &created_timestamp,
            outline_diff,
            reason,
        )?
    } else {
        // Untouched: replace only the chapter task blocks with the shared
        // birth renderer, preserving the owner and all nonchapter content.
        plan_untouched_reconciliation(
            config,
            input,
            request,
            &notes,
            &existing,
            &parsed_existing,
            &effective,
            &chapters_pointer,
            &chapters_bytes,
            &chapters_path,
            &created_timestamp,
            &created_date,
            carried_minute,
            &parent_route,
            &reading,
            outline_diff,
        )?
    };
    if let Some(overlay) = &mut overlay {
        overlay.read_paths = old_store_path.into_iter().collect();
    }
    Ok(overlay)
}

fn existing_owner_mark(contents: &str) -> Option<char> {
    contents.lines().find_map(|line| {
        let stripped = strip_blockquote_prefix(line);
        let mark = task_mark(stripped)?;
        let trimmed = stripped.trim_start();
        if trimmed.contains("^prj") && trimmed.contains("#prj") {
            Some(mark)
        } else {
            None
        }
    })
}

fn existing_owner_created_date(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let stripped = strip_blockquote_prefix(line);
        task_mark(stripped)?;
        let trimmed = stripped.trim_start();
        if !(trimmed.contains("^prj") && trimmed.contains("#prj")) {
            return None;
        }
        owner_created_date(line)
    })
}

fn existing_created_timestamp(parsed: &ParsedNote) -> Option<String> {
    parsed
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some("created"))
        .and_then(|entry| entry.value.clone())
        .and_then(|value| value.as_string().map(str::to_string))
        .or_else(|| {
            parsed.frontmatter.iter().find_map(|entry| {
                if entry.key.as_deref() != Some("created") {
                    return None;
                }
                let raw = entry.raw.trim();
                raw.split_once(':').map(|(_, value)| {
                    value.trim().trim_matches('"').to_string()
                })
            })
        })
}

fn existing_parent_route(parsed: &ParsedNote) -> Option<String> {
    let entry = parsed
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some(FIELD_PARENT))?;
    if let Some(value) = entry
        .value
        .clone()
        .and_then(|value| value.as_string().map(str::to_string))
    {
        let trimmed = value.trim().trim_matches('"').trim();
        let inner = trimmed
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
            .unwrap_or(trimmed);
        let route = inner.split('#').next().unwrap_or(inner).trim();
        if !route.is_empty() {
            return Some(route.to_string());
        }
        return None;
    }
    let raw = entry.raw.trim();
    let (_, value) = raw.split_once(':')?;
    let value = value.trim().trim_matches('"').trim();
    let inner = value
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
        .unwrap_or(value);
    let route = inner.split('#').next().unwrap_or(inner).trim();
    (!route.is_empty()).then(|| route.to_string())
}

fn existing_reading_type(parsed: &ParsedNote) -> Option<String> {
    let entry = parsed
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some("task_type"))?;
    if let Some(value) = entry
        .value
        .clone()
        .and_then(|value| value.as_string().map(str::to_string))
    {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let raw = entry.raw.trim();
    let (_, value) = raw.split_once(':')?;
    let value = value.trim().trim_matches('"').trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// One parsed chapter task with its canonical sequencing children and any
/// authored remainder.
#[derive(Debug, Clone)]
struct ExistingChapter {
    block_id: String,
    title: String,
    mark: char,
    task_line_index: usize,
    block_end: usize,
    depends_on: Vec<String>,
    blocks: Vec<String>,
    extra_children: Vec<String>,
    task_line: String,
}

fn parse_existing_chapters(contents: &str) -> Vec<ExistingChapter> {
    let lines: Vec<&str> = contents.lines().collect();
    let fenced = crate::native::markdown::fenced_lines(&lines, 0..lines.len());
    let mut chapters = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if fenced.contains(&index) {
            index += 1;
            continue;
        }
        let line = lines[index];
        let stripped = strip_blockquote_prefix(line);
        let Some(mark) = task_mark(stripped) else {
            index += 1;
            continue;
        };
        let trimmed = stripped.trim_start();
        let is_chapter =
            trimmed.split_whitespace().any(|token| token == "#chapter");
        if !is_chapter {
            // Skip the whole nonchapter subtree.
            let indent = line
                .chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .count();
            index += 1;
            while index < lines.len() {
                if lines[index].trim().is_empty() {
                    index += 1;
                    continue;
                }
                let child_indent = lines[index]
                    .chars()
                    .take_while(|character| matches!(character, ' ' | '\t'))
                    .count();
                if child_indent <= indent {
                    break;
                }
                index += 1;
            }
            continue;
        }
        let block_id = trimmed
            .split_whitespace()
            .next_back()
            .and_then(|token| token.strip_prefix('^'))
            .filter(|id| {
                !id.is_empty()
                    && id.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || byte == b'-'
                    })
            })
            .unwrap_or("")
            .to_string();
        if block_id.is_empty() {
            index += 1;
            continue;
        }
        let title = chapter_title_from_line(trimmed);
        // Collect the indented child block.
        let indent = line
            .chars()
            .take_while(|character| matches!(character, ' ' | '\t'))
            .count();
        let mut end = index + 1;
        let mut depends_on = Vec::new();
        let mut blocks = Vec::new();
        let mut extra_children = Vec::new();
        while end < lines.len() {
            if lines[end].trim().is_empty() {
                end += 1;
                continue;
            }
            let child_indent = lines[end]
                .chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .count();
            if child_indent <= indent {
                break;
            }
            let child = lines[end];
            // BLOCKS lines are a separate projection (never Depends-On
            // inputs); Depends-On lines use the dependency parser.
            if crate::native::task_dependencies::blocks::is_blocks_line(child) {
                match crate::native::task_dependencies::blocks::parse_blocks_line(
                    child,
                ) {
                    crate::native::task_dependencies::blocks::BlocksLine::Accepted {
                        links,
                        ..
                    } => {
                        for link in links {
                            if link.target.is_empty()
                                && !link.block_id.is_empty()
                            {
                                blocks.push(link.block_id);
                            } else {
                                extra_children.push(child.to_string());
                            }
                        }
                    }
                    _ => extra_children.push(child.to_string()),
                }
            } else if let crate::native::task_dependencies::DependencyLine::Accepted {
                links,
                ..
            } = crate::native::task_dependencies::parse::parse_dependency_line(
                child,
            ) {
                for link in links {
                    if link.target.is_empty() && !link.block_id.is_empty() {
                        depends_on.push(link.block_id);
                    } else {
                        extra_children.push(child.to_string());
                    }
                }
            } else {
                extra_children.push(child.to_string());
            }
            end += 1;
        }
        chapters.push(ExistingChapter {
            block_id,
            title,
            mark,
            task_line_index: index,
            block_end: end,
            depends_on,
            blocks,
            extra_children,
            task_line: line.to_string(),
        });
        index = end;
    }
    chapters
}

/// Every `#chapter` task must be a proven chapter span. One without a
/// readable block identity, or nested where the chapter reader cannot own
/// it, makes an untouched replacement unprovable.
fn unproven_chapter_tasks(contents: &str, proven: usize) -> Option<String> {
    let lines: Vec<&str> = contents.lines().collect();
    let fenced = crate::native::markdown::fenced_lines(&lines, 0..lines.len());
    let tagged = lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            let stripped = strip_blockquote_prefix(line);
            !fenced.contains(index)
                && task_mark(stripped).is_some()
                && stripped.split_whitespace().any(|token| token == "#chapter")
        })
        .count();
    (tagged != proven).then(|| {
        format!(
            "{tagged} #chapter tasks but only {proven} have a provable chapter identity; preserving authored work"
        )
    })
}

fn chapter_title_from_line(trimmed: &str) -> String {
    // Display title: task text after the checkbox, before tags/fields/ids.
    let after_checkbox = trimmed
        .split_once("] ")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let mut end = after_checkbox.len();
    for marker in [" #task", " #chapter", " #hide", " [", " ^", " #prj"] {
        if let Some(position) = after_checkbox.find(marker) {
            end = end.min(position);
        }
    }
    after_checkbox[..end].trim_end().to_string()
}

/// Conservative classification: any progress, authorship, or structural
/// deviation protects the existing tasks. Ordinary generated Depends-On
/// and BLOCKS children are the only ignored differences.
fn classify_protected(
    chapters: &[ExistingChapter],
    old_outline: Option<&BookOutline>,
    expected_reading: &str,
    expected_created: &str,
    project_path: &Path,
) -> Option<String> {
    for (index, chapter) in chapters.iter().enumerate() {
        if !matches!(chapter.mark, ' ' | '?') {
            return Some(format!(
                "chapter ^{} has progress or a commitment (mark '{}'); preserving progress",
                chapter.block_id, chapter.mark
            ));
        }
        if !chapter.extra_children.is_empty() {
            return Some(format!(
                "chapter ^{} has authored children; preserving authored work",
                chapter.block_id
            ));
        }
        let is_first = index == 0;
        let is_last = index + 1 >= chapters.len();
        let expected_id = if is_last {
            None
        } else {
            crate::native::task_dependencies::dependency_id(
                project_path,
                &chapter.block_id,
            )
            .ok()
        };
        let expected_prev = if is_first {
            None
        } else {
            crate::native::task_dependencies::dependency_id(
                project_path,
                &chapters[index - 1].block_id,
            )
            .ok()
        };
        if has_custom_fields(
            &chapter.task_line,
            expected_reading,
            if is_first {
                Some(expected_created)
            } else {
                None
            },
            expected_id.as_deref(),
            expected_prev.as_deref(),
        ) {
            return Some(format!(
                "chapter ^{} has custom fields; preserving authored work",
                chapter.block_id
            ));
        }
        if has_authored_tags(&chapter.task_line) {
            return Some(format!(
                "chapter ^{} has authored tags; preserving authored work",
                chapter.block_id
            ));
        }
    }
    let Some(old) = old_outline else {
        return Some(
            "existing chapters have no readable chapters.json baseline; preserving progress"
                .to_string(),
        );
    };
    let old_story: Vec<_> = old
        .entries
        .iter()
        .filter(|entry| {
            entry.role == crate::native::books::outline::ChapterRole::Chapter
        })
        .collect();
    if chapters.len() != old_story.len() {
        return Some(format!(
            "existing project has {} chapters but the stored outline has {}; preserving authored work",
            chapters.len(),
            old_story.len()
        ));
    }
    for (chapter, entry) in chapters.iter().zip(old_story.iter()) {
        let Some(expected_id) = entry.block_id.as_deref() else {
            return Some(
                "stored outline has a chapter without a task ID; preserving progress"
                    .to_string(),
            );
        };
        if chapter.block_id != expected_id {
            return Some(format!(
                "chapter ^{} does not match the stored outline ^{expected_id}; preserving authored work",
                chapter.block_id
            ));
        }
        let mut expected_title = entry.display_title.clone();
        if let Some(length) = &entry.length {
            expected_title.push_str(&format!(
                " · {}",
                crate::native::books::outline::format_length(length)
            ));
        }
        if chapter.title != expected_title {
            return Some(format!(
                "chapter ^{} has a custom title; preserving authored work",
                chapter.block_id
            ));
        }
    }
    // Chain must match file order exactly; intentionally authored
    // divergent chains are never repaired here.
    for (position, chapter) in chapters.iter().enumerate() {
        let want_depends: Vec<String> = if position == 0 {
            Vec::new()
        } else {
            vec![chapters[position - 1].block_id.clone()]
        };
        if chapter.depends_on != want_depends {
            return Some(format!(
                "chapter ^{} has an altered Depends-On chain; preserving authored work",
                chapter.block_id
            ));
        }
        let want_blocks: Vec<String> = if position + 1 < chapters.len() {
            vec![chapters[position + 1].block_id.clone()]
        } else {
            Vec::new()
        };
        if chapter.blocks != want_blocks {
            return Some(format!(
                "chapter ^{} has an altered BLOCKS chain; preserving authored work",
                chapter.block_id
            ));
        }
    }
    None
}

/// The first chapter's valid birth minute when it falls on
/// `expected_created`: the companion `bob ref create` stamps at birth.
/// Anything else (no companion, duplicated, misplaced, invalid, or on
/// another day) is `None`, so the line reads as authored work.
fn first_chapter_birth_minute(
    task_line: &str,
    expected_created: &str,
) -> Option<chrono::NaiveDateTime> {
    let minute = crate::native::task_instants::task_instants(task_line)
        .created?
        .minute?;
    let want =
        NaiveDate::parse_from_str(expected_created.trim(), "%Y-%m-%d").ok()?;
    (minute.date() == want).then_some(minute)
}

fn has_custom_fields(
    task_line: &str,
    expected_reading: &str,
    expected_created: Option<&str>,
    expected_id: Option<&str>,
    expected_depends_on: Option<&str>,
) -> bool {
    let mut seen_type = false;
    let mut seen_created = false;
    let mut seen_created_at = false;
    let mut seen_id = false;
    let mut seen_depends = false;
    // The first chapter is born with a `created_at`; exactly one valid
    // companion on its `created` date is generated, not authored.
    let birth_minute = expected_created
        .and_then(|want| first_chapter_birth_minute(task_line, want));
    for field in all_inline_fields(task_line) {
        let key = field.key.to_ascii_lowercase();
        match key.as_str() {
            "created_at"
                if field.key == "created_at"
                    && birth_minute.is_some()
                    && !seen_created_at =>
            {
                seen_created_at = true;
            }
            "type" => {
                seen_type = true;
                if field.value.trim() != expected_reading {
                    return true;
                }
            }
            "created" => {
                seen_created = true;
                match expected_created {
                    Some(want) if field.value.trim() == want => {}
                    _ => return true,
                }
            }
            "id" => {
                seen_id = true;
                match expected_id {
                    Some(want) if field.value.trim() == want => {}
                    _ => return true,
                }
            }
            "dependson" => {
                seen_depends = true;
                // Generated chapters project exactly their predecessor; an
                // extra or different inline dependency is authored.
                match expected_depends_on {
                    Some(want) if field.value.trim() == want => {}
                    _ => return true,
                }
            }
            "fresh" => {
                // Chapters carry `[created::]`, never `[fresh::]`; any
                // freshness is authored progress.
                return true;
            }
            _ => return true,
        }
    }
    // Generated chapters always carry `[type::]`; a missing type is an
    // authored removal. First chapters carry `[created::]`; later chapters
    // carry none. Non-last chapters carry `[id::]`; the last carries none.
    if !seen_type {
        return true;
    }
    if expected_created.is_some() != seen_created {
        return true;
    }
    if expected_id.is_some() != seen_id {
        return true;
    }
    if expected_depends_on.is_some() != seen_depends {
        // Inline dependsOn mirrors the child Depends-On line; require the
        // same presence so an authored inline removal protects.
        return true;
    }
    // A stale `prj_is_blocked` tag on a chapter is generated only under an
    // inherited block; treat any other `#..._blocked` tag as authored.
    if task_line.contains("prj_is_blocked") {
        return true;
    }
    false
}

/// Any `#tag` beyond the generated `#task`/`#chapter` pair is authored.
/// `#hide` on a chapter, custom types, and topical tags all protect.
fn has_authored_tags(task_line: &str) -> bool {
    for token in task_line.split_whitespace() {
        if !token.starts_with('#') {
            continue;
        }
        // Strip trailing punctuation that can cling to tags in prose.
        let tag = token
            .trim_end_matches([',', '.', ';', ':', '!', '?', ')', ']', '"']);
        let lower = tag.to_ascii_lowercase();
        if matches!(lower.as_str(), "#task" | "#chapter") {
            continue;
        }
        // `^block` ids are not tags; block-id parsing already handled them.
        if tag.starts_with("#^") {
            continue;
        }
        return true;
    }
    false
}

/// Refuse to delete or repurpose a chapter that live vault text still links
/// to, including authored prose in the book project or reference note.
/// Identical reruns keep every identity, so they never trip this guard.
fn external_chapter_blocker(
    notes: &BTreeMap<PathBuf, String>,
    dest_rel: &Path,
    ref_rel: &Path,
    old_outline: Option<&BookOutline>,
    fresh: &BookOutline,
) -> Option<String> {
    let old_ids: BTreeSet<String> = old_outline
        .map(|outline| {
            outline
                .entries
                .iter()
                .filter(|entry| {
                    entry.role
                        == crate::native::books::outline::ChapterRole::Chapter
                })
                .filter_map(|entry| entry.block_id.clone())
                .collect()
        })
        .unwrap_or_default();
    if old_ids.is_empty() {
        return None;
    }
    let fresh_ids: BTreeSet<String> = fresh
        .entries
        .iter()
        .filter(|entry| {
            entry.role == crate::native::books::outline::ChapterRole::Chapter
        })
        .filter_map(|entry| entry.block_id.clone())
        .collect();
    let fresh_titles: BTreeMap<String, String> = fresh
        .entries
        .iter()
        .filter(|entry| {
            entry.role == crate::native::books::outline::ChapterRole::Chapter
        })
        .filter_map(|entry| {
            entry
                .block_id
                .clone()
                .map(|id| (id, entry.display_title.clone()))
        })
        .collect();
    let old_titles: BTreeMap<String, String> = old_outline
        .map(|outline| {
            outline
                .entries
                .iter()
                .filter(|entry| {
                    entry.role
                        == crate::native::books::outline::ChapterRole::Chapter
                })
                .filter_map(|entry| {
                    entry
                        .block_id
                        .clone()
                        .map(|id| (id, entry.display_title.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    // Narrow the guard to chapters the fresh outline would actually drop
    // or retitle; untouched identities with identical titles stay safe.
    let mut at_risk: BTreeSet<String> = BTreeSet::new();
    for id in &old_ids {
        if !fresh_ids.contains(id) {
            at_risk.insert(id.clone());
        } else if old_titles.get(id) != fresh_titles.get(id) {
            at_risk.insert(id.clone());
        }
    }
    if at_risk.is_empty() {
        return None;
    }
    // Probe live consumers with the canonical link-repair grammar that
    // promotion and task moves use: wikilinks and embeds (aliased, `.md`,
    // relative, or same-note), Markdown links (relative or percent-encoded),
    // and derived `[dependsOn::]`/`[id::]` tokens. Fenced code, inline code,
    // and frontmatter are never consumers. Only spans the rewrite safely
    // regenerates are masked: the project's chapter blocks and the
    // reference's generated `## Chapters` catalog; authored prose elsewhere
    // in either note still protects.
    let mut probe = MovedBlockTargets::new();
    for id in &at_risk {
        let Ok(dependency) =
            crate::native::task_dependencies::dependency_id(dest_rel, id)
        else {
            return Some(format!(
                "chapter ^{id} has no canonical dependency identity; preserving progress"
            ));
        };
        probe.insert(
            (dest_rel.to_path_buf(), id.clone()),
            MovedBlockTarget {
                archive_target: CONSUMER_PROBE.to_string(),
                block_id: id.clone(),
                old_dependency_id: dependency,
                new_dependency_id: format!("{CONSUMER_PROBE}__{id}"),
            },
        );
    }
    let index = NoteIndex::from_paths(notes.keys().cloned());
    for (path, contents) in notes {
        // Frozen overwrite history is a snapshot of a previous capture, not
        // a live consumer. A real identical rerun archives the promoted
        // catalog; that archive must not freeze a later authored replacement.
        if is_frozen_history_note(path) {
            continue;
        }
        // Every supported link or dependency form spells the block ID.
        if !at_risk.iter().any(|id| contents.contains(id.as_str())) {
            continue;
        }
        let live = canonicalize_relative_links(
            &mask_regenerated_spans(path, contents, dest_rel, ref_rel),
            path,
        );
        let probed = collect_done::repair_links_in_note_with(
            &live, path, &index, &probe, true,
        );
        if probed.link_count == 0 && probed.dependency_metadata_count == 0 {
            continue;
        }
        // Name the consumed chapter: re-probe one identity at a time, which
        // only runs once a note is already known to consume one.
        let id = probe
            .iter()
            .find(|(key, target)| {
                let single = MovedBlockTargets::from([(
                    (*key).clone(),
                    (*target).clone(),
                )]);
                let hit = collect_done::repair_links_in_note_with(
                    &live, path, &index, &single, true,
                );
                hit.link_count > 0 || hit.dependency_metadata_count > 0
            })
            .map_or("?", |((_, id), _)| id.as_str());
        return Some(format!(
            "chapter ^{id} is linked from {} and the fresh outline would drop or retitle it; preserving progress",
            path.display()
        ));
    }
    None
}

/// Rewrite relative (`./`, `../`) and percent-encoded link targets into the
/// vault-relative spelling the canonical repair grammar resolves, so the
/// consumer probe also sees Obsidian's relative-path and encoded link
/// formats. Only the probe reads this text; it never reaches a postimage.
/// Targets that escape the vault or do not decode as UTF-8 stay verbatim.
fn canonicalize_relative_links(contents: &str, current: &Path) -> String {
    let folder = current.parent().unwrap_or(Path::new(""));
    let mut out = String::with_capacity(contents.len());
    for line in contents.split_inclusive('\n') {
        out.push_str(&canonicalize_line_links(line, folder));
    }
    out
}

fn canonicalize_line_links(line: &str, folder: &Path) -> String {
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    loop {
        let wiki = line[cursor..].find("[[").map(|at| (at + cursor, "]]"));
        let markdown = line[cursor..].find("](").map(|at| (at + cursor, ")"));
        let Some((open, close)) = [wiki, markdown]
            .into_iter()
            .flatten()
            .min_by_key(|(at, _)| *at)
        else {
            break;
        };
        let target_start = open + 2;
        let Some(length) = line[target_start..].find(close) else {
            break;
        };
        let target_end = target_start + length;
        out.push_str(&line[cursor..target_start]);
        let inner = &line[target_start..target_end];
        // A wikilink alias rides after the target unchanged.
        let target = if close == "]]" {
            inner.split('|').next().unwrap_or(inner)
        } else {
            inner
        };
        match canonical_link_target(target, folder) {
            Some(canonical) => {
                out.push_str(&canonical);
                out.push_str(&inner[target.len()..]);
            }
            None => out.push_str(inner),
        }
        cursor = target_end;
    }
    out.push_str(&line[cursor..]);
    out
}

fn canonical_link_target(target: &str, folder: &Path) -> Option<String> {
    if !(target.contains('%')
        || target.starts_with("./")
        || target.starts_with("../"))
    {
        return None;
    }
    let decoded = percent_decode_utf8(target)?;
    let (path, fragment) = decoded.split_once('#')?;
    if path.is_empty() {
        return Some(format!("#{fragment}"));
    }
    if !(path.starts_with("./") || path.starts_with("../")) {
        return Some(decoded.clone());
    }
    let mut resolved: Vec<String> = folder
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => {
                Some(part.to_string_lossy().into_owned())
            }
            _ => None,
        })
        .collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                resolved.pop()?;
            }
            part => resolved.push(part.to_string()),
        }
    }
    Some(format!("{}#{fragment}", resolved.join("/")))
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = (*bytes.get(index + 1)? as char).to_digit(16)?;
            let low = (*bytes.get(index + 2)? as char).to_digit(16)?;
            out.push(u8::try_from(high * 16 + low).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Sentinel target for [`external_chapter_blocker`]'s read-only probe; it
/// never reaches a postimage.
const CONSUMER_PROBE: &str = "__bob_book_overwrite_probe__";

/// Blank the spans an untouched replacement regenerates (chapter task
/// blocks in the project, the generated `## Chapters` catalog in the
/// reference) so links inside them are not mistaken for live consumers.
/// Line structure and endings are kept.
fn is_frozen_history_note(path: &Path) -> bool {
    path.components().next().is_some_and(|component| {
        matches!(
            component.as_os_str().to_str(),
            Some("ref_history" | "old_lib" | "lit_review")
        )
    })
}

fn mask_regenerated_spans(
    path: &Path,
    contents: &str,
    dest_rel: &Path,
    ref_rel: &Path,
) -> String {
    let mut masked: BTreeSet<usize> = BTreeSet::new();
    if path == dest_rel {
        for chapter in parse_existing_chapters(contents) {
            masked.extend(chapter.task_line_index..chapter.block_end);
        }
    } else if path == ref_rel {
        let (front_lines, body) = super::super::split_frontmatter(contents)
            .map_or((0, contents.to_string()), |(front, body)| {
                (front.len() + 2, body)
            });
        if let Some((start, end)) =
            crate::native::books::plan::book_chapters_span(&body)
        {
            masked.extend(front_lines + start..=front_lines + end);
        }
    }
    if masked.is_empty() {
        return contents.to_string();
    }
    contents
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| {
            if masked.contains(&index) {
                let logical = line.trim_end_matches(['\r', '\n']);
                &line[logical.len()..]
            } else {
                line
            }
        })
        .collect()
}

/// Stable outline-versus-tasks diff: added, removed, renamed, and
/// reordered/locator lines comparing the fresh outline to the stored
/// outline (falling back to live tasks when the baseline is missing, and
/// preferring surviving tasks when the stored baseline diverges from them).
fn diff_outlines(
    old: Option<&BookOutline>,
    fresh: &BookOutline,
    live: &[ExistingChapter],
) -> Vec<String> {
    let story = |outline: &BookOutline| {
        outline
            .entries
            .iter()
            .filter(|entry| {
                entry.role
                    == crate::native::books::outline::ChapterRole::Chapter
            })
            .filter_map(|entry| {
                entry.block_id.clone().map(|id| {
                    (
                        id,
                        entry.display_title.clone(),
                        locator_label(entry.locator.as_ref()),
                    )
                })
            })
            .collect::<Vec<_>>()
    };
    let fresh_story = story(fresh);
    let stored_story: Option<Vec<(String, String, String)>> = old.map(story);
    let live_story: Vec<(String, String, String)> = live
        .iter()
        .map(|chapter| {
            (
                chapter.block_id.clone(),
                chapter.title.clone(),
                "task".to_string(),
            )
        })
        .collect();
    // When the stored baseline diverges from surviving tasks (authored
    // renames, added/removed chapters), the live tasks are the honest
    // baseline for a protected preview.
    let old_story: Vec<(String, String, String)> = match stored_story {
        Some(stored)
            if stored
                .iter()
                .map(|(id, title, _)| (id, title))
                .eq(live_story.iter().map(|(id, title, _)| (id, title))) =>
        {
            stored
        }
        Some(stored) if live.is_empty() => stored,
        Some(stored) => {
            let stored_ids: BTreeSet<&str> =
                stored.iter().map(|(id, _, _)| id.as_str()).collect();
            let live_ids: BTreeSet<&str> =
                live_story.iter().map(|(id, _, _)| id.as_str()).collect();
            if stored_ids == live_ids {
                stored
            } else {
                live_story.clone()
            }
        }
        None => live_story.clone(),
    };
    let mut diff = Vec::new();
    let old_ids: BTreeSet<&str> =
        old_story.iter().map(|(id, _, _)| id.as_str()).collect();
    let fresh_ids: BTreeSet<&str> =
        fresh_story.iter().map(|(id, _, _)| id.as_str()).collect();
    let old_titles: BTreeMap<&str, &str> = old_story
        .iter()
        .map(|(id, title, _)| (id.as_str(), title.as_str()))
        .collect();
    let fresh_titles: BTreeMap<&str, &str> = fresh_story
        .iter()
        .map(|(id, title, _)| (id.as_str(), title.as_str()))
        .collect();
    let old_locators: BTreeMap<&str, &str> = old_story
        .iter()
        .map(|(id, _, locator)| (id.as_str(), locator.as_str()))
        .collect();
    let fresh_locators: BTreeMap<&str, &str> = fresh_story
        .iter()
        .map(|(id, _, locator)| (id.as_str(), locator.as_str()))
        .collect();
    for (id, title, _) in &fresh_story {
        if !old_ids.contains(id.as_str()) {
            diff.push(format!("added ^{id} ({title})"));
        }
    }
    for (id, title, _) in &old_story {
        if !fresh_ids.contains(id.as_str()) {
            diff.push(format!("removed ^{id} ({title})"));
        }
    }
    for id in old_ids.intersection(&fresh_ids) {
        if old_titles.get(id) != fresh_titles.get(id) {
            diff.push(format!(
                "renamed ^{id}: {} -> {}",
                old_titles.get(id).unwrap_or(&""),
                fresh_titles.get(id).unwrap_or(&"")
            ));
        }
        // Live tasks carry no locator, so only a stored baseline can show a
        // locator change.
        if old_locators
            .get(id)
            .is_some_and(|locator| *locator != "task")
            && old_locators.get(id) != fresh_locators.get(id)
        {
            diff.push(format!(
                "relocated ^{id}: {} -> {}",
                old_locators.get(id).unwrap_or(&"task"),
                fresh_locators.get(id).unwrap_or(&"task"),
            ));
        }
    }
    let old_order: Vec<&str> = old_story
        .iter()
        .map(|(id, _, _)| id.as_str())
        .filter(|id| fresh_ids.contains(*id))
        .collect();
    let fresh_order: Vec<&str> = fresh_story
        .iter()
        .map(|(id, _, _)| id.as_str())
        .filter(|id| old_ids.contains(*id))
        .collect();
    if old_order != fresh_order && !old_order.is_empty() {
        diff.push("reordered chapters".to_string());
        // Name the moved chapters so a preview promises the same order the
        // execution will write.
        for id in old_ids.intersection(&fresh_ids) {
            let old_pos = old_order.iter().position(|item| item == id);
            let fresh_pos = fresh_order.iter().position(|item| item == id);
            if old_pos != fresh_pos {
                diff.push(format!("moved ^{id}"));
            }
        }
    }
    diff.sort();
    diff
}

fn locator_label(
    locator: Option<&crate::native::books::outline::Locator>,
) -> String {
    match locator {
        None => "none".to_string(),
        Some(crate::native::books::outline::Locator::AudioMs { value }) => {
            format!("audio:{value}ms")
        }
        Some(crate::native::books::outline::Locator::PdfPage { value }) => {
            format!("pdf:{value}")
        }
        Some(crate::native::books::outline::Locator::Authored { value }) => {
            format!("authored:{value}")
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_untouched_reconciliation(
    config: &Config,
    input: &OverlayInput<'_>,
    request: &OverwriteRequest,
    notes: &BTreeMap<PathBuf, String>,
    existing: &str,
    _parsed_existing: &ParsedNote,
    effective: &BookOutline,
    chapters_pointer: &str,
    chapters_bytes: &[u8],
    chapters_path: &Path,
    created_timestamp: &str,
    created_date: &str,
    carried_minute: Option<chrono::NaiveDateTime>,
    parent_route: &str,
    reading: &str,
    outline_diff: Vec<String>,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let status = request.explicit_status.as_deref().unwrap_or(input.status);
    let ancestor_blocked = ancestor_is_blocked(&config.bob_dir, parent_route);
    let terminal = matches!(status, "read" | "abandoned");
    let birth_input = BookBirthPlanInput {
        reference_stem: input.stem,
        reference_title: input.title,
        status,
        parent_route,
        reading_type: reading,
        created_date,
        created_timestamp,
        // Only the first chapter is spliced back with it; the owner line
        // is kept byte for byte.
        birth_minute: carried_minute,
        ancestor_blocked,
        terminal,
        effective_outline: effective,
        source_chapters_pointer: Some(chapters_pointer),
    };
    let birth_plan = plan_book_birth(&birth_input).map_err(|error| {
        refusal(
            "parent_mismatch",
            error,
            Some("repair the book project parent and retry"),
        )
    })?;
    let dest_rel = PathBuf::from(book_project_basename(input.stem));
    let dest_contents = splice_chapter_blocks(existing, &birth_plan.chapters)
        .ok_or_else(|| {
        refusal(
            "not_in_sync",
            format!(
                "book project {} has no ## Tasks section for reconciliation",
                dest_rel.display()
            ),
            Some("repair the book project and retry"),
        )
    })?;
    // Preserve the existing frontmatter exactly (timestamps, status, and
    // parent stay exactly as the settled project recorded them).
    let dest_contents = preserve_project_frontmatter(existing, &dest_contents);
    // Explicit `-s` and real title changes use ordinary overwrite
    // semantics on the owner only; finishing never implicitly closes or
    // reopens chapters.
    let dest_contents = apply_owner_edits(&dest_contents, request, input);

    let ref_path = PathBuf::from(input.note_path);
    let ref_base = notes
        .get(&ref_path)
        .cloned()
        .unwrap_or_else(|| input.note_contents.to_string());
    let book_stem = dest_rel
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(input.stem);
    let ref_contents = apply_ref_note_overlay(
        &ref_base,
        book_stem,
        &birth_plan.ref_chapters_region,
        birth_plan.ref_source_chapters.as_deref(),
        false,
    );

    let mut postimages = BTreeMap::new();
    if dest_contents != existing {
        postimages.insert(dest_rel.clone(), dest_contents.clone());
    }
    if ref_contents != ref_base {
        postimages.insert(ref_path.clone(), ref_contents);
    }
    postimages.retain(|path, contents| {
        notes.get(path).map(String::as_str) != Some(contents.as_str())
    });

    let mut created_paths = Vec::new();
    let chapters_rel = PathBuf::from(chapters_pointer);
    if !config.bob_dir.join(&chapters_rel).is_file() {
        created_paths.push(chapters_rel.clone());
        // A rerun that already wrote the identical store keeps no chapter
        // postimage work: the file exists with identical bytes.
        if notes.contains_key(&chapters_rel) {
            created_paths.clear();
        }
    }

    let mut touched: BTreeSet<PathBuf> = BTreeSet::new();
    touched.insert(dest_rel.clone());
    touched.insert(ref_path.clone());
    touched.insert(chapters_rel.clone());
    touched.extend(postimages.keys().cloned());
    for path in &created_paths {
        touched.insert(path.clone());
    }
    let mut touched_paths: Vec<PathBuf> = touched.iter().cloned().collect();
    touched_paths.sort();
    created_paths.sort();
    let preimages = collect_preimages(config, &touched).map_err(|error| {
        refusal(
            "not_in_sync",
            error,
            Some("run bob ref scan -w on the Mac first"),
        )
    })?;

    let owner = format!(
        "{}#^prj",
        vault_relative_link_target(&dest_rel, "destination").map_err(
            |error| {
                refusal(
                    "parent_mismatch",
                    format!(
                        "book project {} is not a vault-relative path ({error})",
                        dest_rel.display()
                    ),
                    Some("use a clean book project path"),
                )
            }
        )?
    );
    let expected_subtree = planned_project_owner_subtree(
        postimages
            .get(&dest_rel)
            .map(String::as_str)
            .unwrap_or(existing),
    )?;

    Ok(Some(BookOverwriteOverlay {
        mode: BookOverwriteMode::ReconcileUntouched,
        source_owner: owner.clone(),
        final_owner: owner,
        source_path: dest_rel.clone(),
        destination_path: dest_rel,
        reference_path: ref_path,
        chapters_path: chapters_path.to_path_buf(),
        reference_stem: input.stem.to_string(),
        outline: effective.clone(),
        reference_chapters_pointer: Some(chapters_pointer.to_string()),
        chapters_pointer: Some(chapters_pointer.to_string()),
        chapters_bytes: Some(chapters_bytes.to_vec()),
        created_timestamp: created_timestamp.to_string(),
        postimages,
        created_paths,
        touched_paths,
        read_paths: Vec::new(),
        preimages,
        link_rewrites: Vec::new(),
        warnings: birth_plan.warnings,
        outline_diff,
        expected_subtree,
    }))
}

#[allow(clippy::too_many_arguments)]
fn plan_protected_reconciliation(
    config: &Config,
    input: &OverlayInput<'_>,
    request: &OverwriteRequest,
    notes: &BTreeMap<PathBuf, String>,
    existing: &str,
    _parsed_existing: &ParsedNote,
    effective: &BookOutline,
    chapters_pointer: &str,
    chapters_bytes: &[u8],
    chapters_path: &Path,
    created_timestamp: &str,
    outline_diff: Vec<String>,
    reason: String,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let dest_rel = PathBuf::from(book_project_basename(input.stem));
    let ref_path = PathBuf::from(input.note_path);
    let ref_base = notes
        .get(&ref_path)
        .cloned()
        .unwrap_or_else(|| input.note_contents.to_string());
    // Re-project the catalog from the surviving tasks so later sync never
    // overwrites preserved titles with the new source outline.
    let preserved_region = render_preserved_chapters_region(
        dest_rel
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(input.stem),
        existing,
        effective,
    );
    // The new source store remains active, while the catalog is projected
    // through surviving tasks so later syncs cannot introduce dead links or
    // overwrite protected task titles.
    let reference_pointer = Some(chapters_pointer.to_string());
    let ref_contents = apply_protected_ref_overlay(
        &ref_base,
        dest_rel
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(input.stem),
        &preserved_region,
        reference_pointer.as_deref(),
        false,
    );

    // Owner edits (explicit `-s`, real title change) are the one allowed
    // project mutation in a protected reconciliation; chapter bytes stay
    // byte-for-byte.
    let edited_project = apply_owner_edits(existing, request, input);
    let mut postimages = BTreeMap::new();
    if ref_contents != ref_base {
        postimages.insert(ref_path.clone(), ref_contents);
    }
    if edited_project != existing {
        postimages.insert(dest_rel.clone(), edited_project.clone());
    }
    // The project itself otherwise stays byte-for-byte; never stage it.
    postimages.retain(|path, contents| {
        notes.get(path).map(String::as_str) != Some(contents.as_str())
    });

    let mut created_paths = Vec::new();
    let chapters_rel = PathBuf::from(chapters_pointer);
    if !config.bob_dir.join(&chapters_rel).is_file() {
        created_paths.push(chapters_rel.clone());
        if notes.contains_key(&chapters_rel) {
            created_paths.clear();
        }
    }

    let mut touched: BTreeSet<PathBuf> = BTreeSet::new();
    touched.insert(dest_rel.clone());
    touched.insert(ref_path.clone());
    touched.insert(chapters_rel.clone());
    touched.extend(postimages.keys().cloned());
    for path in &created_paths {
        touched.insert(path.clone());
    }
    let mut touched_paths: Vec<PathBuf> = touched.iter().cloned().collect();
    touched_paths.sort();
    created_paths.sort();
    let preimages = collect_preimages(config, &touched).map_err(|error| {
        refusal(
            "not_in_sync",
            error,
            Some("run bob ref scan -w on the Mac first"),
        )
    })?;

    let owner = format!(
        "{}#^prj",
        vault_relative_link_target(&dest_rel, "destination").map_err(
            |error| {
                refusal(
                    "parent_mismatch",
                    format!(
                        "book project {} is not a vault-relative path ({error})",
                        dest_rel.display()
                    ),
                    Some("use a clean book project path"),
                )
            }
        )?
    );
    let expected_subtree = planned_project_owner_subtree(
        postimages
            .get(&dest_rel)
            .map(String::as_str)
            .unwrap_or(&edited_project),
    )?;

    let mut warnings = vec![reason];
    for line in &outline_diff {
        warnings.push(format!("chapters: {line}"));
    }
    if effective.story_count() == 0 {
        warnings.push(format!(
            "no confident chapter source for `{}`; preserving {} existing chapters",
            input.stem,
            parse_existing_chapters(existing).len()
        ));
    }

    Ok(Some(BookOverwriteOverlay {
        mode: BookOverwriteMode::ReconcileProtected,
        source_owner: owner.clone(),
        final_owner: owner,
        source_path: dest_rel.clone(),
        destination_path: dest_rel,
        reference_path: ref_path,
        chapters_path: chapters_path.to_path_buf(),
        reference_stem: input.stem.to_string(),
        outline: effective.clone(),
        reference_chapters_pointer: reference_pointer,
        chapters_pointer: Some(chapters_pointer.to_string()),
        chapters_bytes: Some(chapters_bytes.to_vec()),
        created_timestamp: created_timestamp.to_string(),
        postimages,
        created_paths,
        touched_paths,
        read_paths: Vec::new(),
        preimages,
        link_rewrites: Vec::new(),
        warnings,
        outline_diff,
        expected_subtree,
    }))
}

/// Replace only the chapter task blocks in `existing` with the freshly
/// rendered `chapters`, preserving the owner and all nonchapter content.
/// Returns `None` when no `## Tasks` section exists.
fn splice_chapter_blocks(
    existing: &str,
    chapters: &[crate::native::books::plan::PlannedChapter],
) -> Option<String> {
    let lines: Vec<&str> = existing.split_inclusive('\n').collect();
    let mut tasks_at = None;
    for (index, line) in lines.iter().enumerate() {
        let logical = line.trim_end_matches(['\r', '\n']);
        if crate::native::markdown::atx_heading(logical).is_some_and(
            |(level, title)| {
                level == 2 && title.trim().eq_ignore_ascii_case("tasks")
            },
        ) {
            tasks_at = Some(index);
            break;
        }
    }
    let tasks_at = tasks_at?;
    let newline = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let emit_chapter =
        |out: &mut String,
         chapter: &crate::native::books::plan::PlannedChapter| {
            out.push_str(&chapter.task_line);
            out.push_str(newline);
            if let Some(depends) = &chapter.depends_on_line {
                out.push_str(depends);
                out.push_str(newline);
            }
            if let Some(blocks) = &chapter.blocks_line {
                out.push_str(blocks);
                out.push_str(newline);
            }
        };
    // Find the first chapter task at top level after `## Tasks`.
    let parsed = parse_existing_chapters(existing);
    // Line indices from `lines()` align 1:1 with split_inclusive offsets.
    if parsed.is_empty() {
        // Empty project: insert after `## Tasks` and any blank lines.
        let mut insert_at = tasks_at + 1;
        while insert_at < lines.len()
            && lines[insert_at]
                .trim_end_matches(['\r', '\n'])
                .trim()
                .is_empty()
        {
            insert_at += 1;
        }
        let mut out = String::new();
        for (index, line) in lines.iter().enumerate() {
            if index == insert_at {
                for chapter in chapters {
                    emit_chapter(&mut out, chapter);
                }
            }
            out.push_str(line);
        }
        if insert_at >= lines.len() {
            for chapter in chapters {
                emit_chapter(&mut out, chapter);
            }
        }
        return Some(ensure_owner_hide(&out, !chapters.is_empty()));
    }
    // Replace each proven chapter span individually so intervening prose,
    // ordinary tasks, headings, and surrounding bytes survive. Fresh extras
    // (added chapters) are appended at the last span; removed chapters
    // simply leave their span empty while gaps stay in place.
    // A parsed chapter block also absorbs the blank lines before the next
    // sibling; those separators are authored layout, so each replaced span
    // ends at its last non-blank line.
    let spans: Vec<(usize, usize)> = parsed
        .iter()
        .map(|chapter| {
            let mut end = chapter.block_end;
            while end > chapter.task_line_index + 1
                && lines[end - 1].trim().is_empty()
            {
                end -= 1;
            }
            (chapter.task_line_index, end)
        })
        .collect();
    let mut span_starts: BTreeMap<usize, usize> = BTreeMap::new();
    for (span_index, (start, _)) in spans.iter().enumerate() {
        span_starts.insert(*start, span_index);
    }
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(&span_index) = span_starts.get(&index) {
            // Emit the matching fresh chapter, or extras at the last span.
            if span_index < chapters.len() {
                emit_chapter(&mut out, &chapters[span_index]);
                if span_index == spans.len() - 1 {
                    for extra in chapters.iter().skip(spans.len()) {
                        emit_chapter(&mut out, extra);
                    }
                }
            } else if span_index == spans.len() - 1 {
                for extra in chapters.iter().skip(spans.len()) {
                    emit_chapter(&mut out, extra);
                }
            }
            // Skip only this chapter's own block; gaps fall through below.
            let (_, end) = spans[span_index];
            // Advance by continuing: the loop will skip lines until `end`
            // via the `skipped` set below.
            let _ = end;
            continue;
        }
        // Skip lines strictly inside a chapter span (not at its start).
        let mut inside = false;
        for (start, end) in &spans {
            if index > *start && index < *end {
                inside = true;
                break;
            }
        }
        if inside {
            continue;
        }
        out.push_str(line);
    }
    // Handle a fresh outline longer than the old spans when the old project
    // had no parseable spans (unreachable here) or trailing content: the
    // extras were already emitted at the last span above.
    Some(ensure_owner_hide(&out, !chapters.is_empty()))
}

/// Apply the owner edits ordinary overwrite makes to a reading task,
/// separately from protected chapter bytes: an explicit `-s` sets the owner
/// mark (stamping a close date when it finishes or abandons the book), and
/// a real title change rewrites the alias of owner links that target the
/// reference note while keeping a ` (vN)` suffix. Without an explicit status
/// the owner keeps its mark and history, an unchanged title keeps any custom
/// alias byte-identical, and finishing never implicitly closes or reopens
/// chapters.
fn apply_owner_edits(
    contents: &str,
    request: &OverwriteRequest,
    input: &OverlayInput<'_>,
) -> String {
    let explicit_mark = request
        .explicit_status
        .as_deref()
        .and_then(|status| super::execute::status_to_mark(status).ok());
    let title_changed = input.title != input.existing_title;
    if explicit_mark.is_none() && !title_changed {
        return contents.to_string();
    }
    let mut out = String::with_capacity(contents.len());
    let mut edited_owner = false;
    for line in contents.split_inclusive('\n') {
        let logical = line.trim_end_matches(['\r', '\n']);
        if edited_owner || !is_project_owner_line(logical) {
            out.push_str(line);
            continue;
        }
        edited_owner = true;
        let mut edited = logical.to_string();
        if title_changed {
            edited = super::execute::rewrite_task_alias(
                &edited,
                input.note_path,
                input.note_path,
                input.title,
            )
            .0;
        }
        if let Some(mark) = explicit_mark
            && let Ok(updated) = super::execute::rewrite_task_subtree(
                &edited,
                input.note_path,
                input.note_path,
                input.title,
                mark,
                true,
                false,
            )
        {
            edited = updated;
        }
        out.push_str(&edited);
        out.push_str(&line[logical.len()..]);
    }
    out
}

fn is_project_owner_line(logical: &str) -> bool {
    let trimmed = logical.trim_start();
    trimmed.contains("^prj")
        && trimmed.contains("#prj")
        && task_mark(strip_blockquote_prefix(logical)).is_some()
}

/// Ensure the project owner carries `#hide` when chapters exist so an
/// empty-to-chapter fill settles and later reconcile/sync are no-ops.
/// Preserves the owner's mark, fields, and history; only adds the tag.
fn ensure_owner_hide(contents: &str, hide_needed: bool) -> String {
    if !hide_needed {
        return contents.to_string();
    }
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let mut out = String::new();
    let mut done = false;
    for line in lines {
        if !done {
            let logical = line.trim_end_matches(['\r', '\n']);
            let ending = &line[logical.len()..];
            let trimmed = logical.trim_start();
            if trimmed.contains("^prj") && trimmed.contains("#prj") {
                if !trimmed.split_whitespace().any(|token| token == "#hide") {
                    // Insert before the trailing block id to keep `^prj` last.
                    let indent_len = line
                        .chars()
                        .take_while(|c| matches!(c, ' ' | '\t'))
                        .count();
                    let indent = &line[..indent_len];
                    let rest = &logical[indent_len..];
                    if let Some(pos) = rest.rfind("^prj") {
                        let (before, after) = rest.split_at(pos);
                        let before = before.trim_end();
                        out.push_str(indent);
                        out.push_str(before);
                        out.push_str(" #hide ");
                        out.push_str(after);
                        out.push_str(ending);
                        done = true;
                        continue;
                    }
                } else {
                    done = true;
                }
            }
        }
        out.push_str(line);
    }
    out
}

fn preserve_project_frontmatter(existing: &str, rendered: &str) -> String {
    let existing_parsed = parse_note(existing);
    let mut rendered_parsed = parse_note(rendered);
    rendered_parsed.frontmatter = existing_parsed.frontmatter;
    rendered_parsed.render_original()
}

/// Render the reference `## Chapters` catalog from the surviving live
/// tasks (not the fresh outline) so no dead link is introduced.
fn render_preserved_chapters_region(
    book_stem: &str,
    project: &str,
    source: &BookOutline,
) -> String {
    let catalog =
        crate::native::books::maintenance::catalog_outline_for_project(
            source, project,
        );
    crate::native::books::plan::render_book_chapters_region(book_stem, &catalog)
}

fn apply_protected_ref_overlay(
    contents: &str,
    book_stem: &str,
    chapters_region: &str,
    source_chapters: Option<&str>,
    clear_source_chapters: bool,
) -> String {
    apply_ref_note_overlay(
        contents,
        book_stem,
        chapters_region,
        source_chapters,
        clear_source_chapters,
    )
}

fn selection_for(request: &BookBirthRequest) -> BookBirthSelection {
    match request {
        BookBirthRequest::WholeBook => BookBirthSelection::WholeBook,
        BookBirthRequest::Authored(outline) => {
            BookBirthSelection::Outline(outline.clone())
        }
        BookBirthRequest::Automatic => BookBirthSelection::NoSource,
    }
}

fn load_markdown(
    config: &Config,
) -> Result<BTreeMap<PathBuf, String>, OverwriteRefusal> {
    let files = collect_done::link_repair_markdown_files(&config.bob_dir)
        .map_err(|error| {
            refusal(
                "not_in_sync",
                format!("could not scan vault Markdown: {error}"),
                Some("check vault Markdown readability and retry"),
            )
        })?;
    let mut notes = BTreeMap::new();
    for absolute in files {
        let relative = absolute
            .strip_prefix(&config.bob_dir)
            .unwrap_or(&absolute)
            .to_path_buf();
        let contents = fs::read_to_string(&absolute).map_err(|error| {
            refusal(
                "not_in_sync",
                format!("could not read {}: {error}", relative.display()),
                Some("check vault Markdown readability and retry"),
            )
        })?;
        notes.insert(relative, contents);
    }
    Ok(notes)
}

fn open_claimants(
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
    note_path: &Path,
    _stem: &str,
) -> Vec<(PathBuf, usize)> {
    let mut claimants = Vec::new();
    for (path, contents) in notes {
        for (line_index, line) in contents.lines().enumerate() {
            let stripped = strip_blockquote_prefix(line);
            let Some(mark) = task_mark(stripped) else {
                continue;
            };
            let _ = mark;
            if !has_ref_token(stripped) {
                continue;
            }
            if !owner_line_claims_reference(stripped, path, note_path, index) {
                continue;
            }
            claimants.push((path.clone(), line_index));
        }
    }
    claimants
}

fn owner_claims_reference(
    contents: &str,
    current_path: &Path,
    note_path: &Path,
    index: &NoteIndex,
) -> bool {
    contents.lines().any(|line| {
        let stripped = strip_blockquote_prefix(line);
        let Some(task) = task_mark(stripped) else {
            return false;
        };
        let _ = task;
        let trimmed = stripped.trim_start();
        trimmed.contains("#prj")
            && trimmed.contains("#ref")
            && trimmed.contains("^prj")
            && owner_line_claims_reference(
                stripped,
                current_path,
                note_path,
                index,
            )
    })
}

fn owner_line_claims_reference(
    line: &str,
    current_path: &Path,
    note_path: &Path,
    index: &NoteIndex,
) -> bool {
    let Some(inner) = first_wiki_inner(line) else {
        return false;
    };
    let target = wiki_path(inner);
    let Some(resolved) = index.resolve(Some(current_path), target) else {
        return false;
    };
    slash_path(&resolved) == slash_path(note_path)
}

/// Rewrite each accepted, non-canonical LINKED FROM line in `contents` to
/// its canonical sorted form. Lines with duplicate entries, malformed
/// lines, and every other line pass through unchanged (reconcile owns
/// deduplication and repair).
fn canonicalize_linked_from_lines(contents: &str) -> String {
    use crate::native::task_relations::{
        format::format_linked_from_line, parse::parse_linked_from_line,
        LinkedFromLine,
    };

    let mut out = String::with_capacity(contents.len());
    for raw in contents.split_inclusive('\n') {
        let (line, ending) = match raw.strip_suffix("\r\n") {
            Some(line) => (line, "\r\n"),
            None => match raw.strip_suffix('\n') {
                Some(line) => (line, "\n"),
                None => (raw, ""),
            },
        };
        let LinkedFromLine::Accepted {
            entries,
            canonical: false,
        } = parse_linked_from_line(line)
        else {
            out.push_str(raw);
            continue;
        };
        let display: Vec<(String, Option<String>)> = entries
            .iter()
            .map(|entry| (entry.canonical_text(), entry.storage_label()))
            .collect();
        let unique: BTreeSet<&String> =
            display.iter().map(|(link, _)| link).collect();
        if unique.len() != display.len() {
            out.push_str(raw);
            continue;
        }
        let indent_len =
            line.len() - line.trim_start_matches([' ', '\t']).len();
        out.push_str(&format_linked_from_line(&line[..indent_len], &display));
        out.push_str(ending);
    }
    out
}

fn first_wiki_inner(line: &str) -> Option<&str> {
    let start = line.find("[[")?;
    let rest = &line[start + 2..];
    let end = rest.find("]]")?;
    Some(&rest[..end])
}

fn wiki_path(inner: &str) -> &str {
    let target = inner.split('|').next().unwrap_or(inner).trim();
    target.split('#').next().unwrap_or(target).trim()
}

fn slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn route_for_path(path: &str) -> String {
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(path)
        .to_string()
}

fn parent_refusal(route: &str, error: &ParentError) -> OverwriteRefusal {
    let detail = error
        .message()
        .lines()
        .next()
        .unwrap_or("parent is invalid")
        .to_string();
    refusal(
        "parent_mismatch",
        format!("book promotion needs an open area or project parent for {route}; {detail}"),
        Some("pick an open area or project parent (run 'bob capture-targets' to list them)"),
    )
}

fn ancestor_is_blocked(bob_dir: &Path, parent_route: &str) -> bool {
    let path = bob_dir.join(format!("{parent_route}.md"));
    let Ok(contents) = fs::read_to_string(path) else {
        return false;
    };
    contents.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.contains("^prj")
            && (trimmed.contains("#prj_is_blocked")
                || trimmed.starts_with("- [?]")
                || trimmed.contains("- [?] "))
    })
}

fn reading_type() -> String {
    bob_config::load_plan_config(&bob_config::config_path())
        .ok()
        .and_then(|config| config.reading_theme().map(str::to_string))
        .unwrap_or_else(|| "READ".to_string())
}

fn owner_created_date(line: &str) -> Option<String> {
    all_inline_fields(line)
        .into_iter()
        .find(|field| field.key == "created")
        .map(|field| field.value)
}

fn owner_mark(current: char, explicit_status: Option<&str>) -> char {
    match explicit_status {
        Some("ready") => ' ',
        Some("next") => '*',
        Some("wip" | "in_progress") => '/',
        Some("blocked") => '?',
        Some("read") => 'x',
        Some("abandoned") => '-',
        Some(other) => status_mark(other),
        None => current,
    }
}

/// Mapped classic-promotion anatomy: the `^prj` owner keeps only managed
/// children; outer reqs/subtasks become `## Tasks` rows; notes and drawers
/// become project H2s.
struct PromotedAnatomy {
    owner_fragment: String,
    task_blocks: Vec<String>,
    sections: Vec<PromotedSection>,
}

struct PromotedSection {
    title: String,
    body: String,
}

fn map_promoted_anatomy(
    fragment: &str,
    created_date: &str,
) -> Result<PromotedAnatomy, OverwriteRefusal> {
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let spans = line_spans(fragment);
    if spans.is_empty() {
        return Ok(PromotedAnatomy {
            owner_fragment: fragment.to_string(),
            task_blocks: Vec::new(),
            sections: Vec::new(),
        });
    }
    let owner_idx = spans
        .iter()
        .position(|span| {
            let trimmed = span.text.trim_start();
            trimmed.contains("^prj") && trimmed.contains("#prj")
        })
        .unwrap_or(0);
    let rows =
        task_anatomy(fragment, &settings.global_filter, &settings.gmail_folder);
    refuse_drawer_attempts(&spans, &rows, owner_idx)?;

    let direct: Vec<usize> = rows
        .iter()
        .filter(|row| row.owner_line == owner_idx && row.depth == 1)
        .map(|row| row.line_index)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    if direct.is_empty() {
        return Ok(PromotedAnatomy {
            owner_fragment: fragment.to_string(),
            task_blocks: Vec::new(),
            sections: Vec::new(),
        });
    }

    let role_at = |line: usize| {
        rows.iter()
            .find(|row| row.line_index == line)
            .map(|row| row.role)
    };

    let mut owner = String::new();
    owner.push_str(span_bytes(fragment, &spans, owner_idx, direct[0]));
    let mut task_blocks = Vec::new();
    let mut sections = Vec::new();
    for (position, &start) in direct.iter().enumerate() {
        let end = direct.get(position + 1).copied().unwrap_or(spans.len());
        let span = span_bytes(fragment, &spans, start, end);
        match role_at(start) {
            Some(
                AnatomyRole::Link
                | AnatomyRole::LogHeader
                | AnatomyRole::LogEntry
                | AnatomyRole::SaseBlock,
            ) => {
                owner.push_str(span);
            }
            Some(AnatomyRole::Req)
                if req_mark(spans[start].text) == Some('>') =>
            {
                push_notes(&mut sections, rebase_to_column_zero(span));
            }
            Some(AnatomyRole::Req) => {
                task_blocks.push(promote_req_or_subtask(
                    span,
                    created_date,
                    false,
                    &settings,
                ));
            }
            Some(AnatomyRole::Subtask) => {
                task_blocks.push(promote_req_or_subtask(
                    span,
                    created_date,
                    true,
                    &settings,
                ));
            }
            Some(AnatomyRole::Answer) => {
                let note = answer_as_note(span);
                push_notes(&mut sections, rebase_to_column_zero(&note));
            }
            Some(AnatomyRole::Drawer) => {
                map_drawer_span(span, spans[start].text, &mut sections)?;
            }
            Some(
                AnatomyRole::Note
                | AnatomyRole::Wire
                | AnatomyRole::Warning
                | AnatomyRole::Checklist,
            )
            | None => {
                push_notes(&mut sections, rebase_to_column_zero(span));
            }
        }
    }

    Ok(PromotedAnatomy {
        owner_fragment: owner,
        task_blocks,
        sections,
    })
}

fn refuse_drawer_attempts(
    spans: &[LineSpan<'_>],
    rows: &[crate::native::task_anatomy::AnatomyRow],
    owner_idx: usize,
) -> Result<(), OverwriteRefusal> {
    for row in rows {
        if row.owner_line != owner_idx || row.depth != 1 {
            continue;
        }
        match row.role {
            AnatomyRole::Link
            | AnatomyRole::LogHeader
            | AnatomyRole::LogEntry
            | AnatomyRole::Answer
            | AnatomyRole::Req
            | AnatomyRole::Subtask => continue,
            _ => {}
        }
        let Some(body) = list_item_body(spans[row.line_index].text) else {
            continue;
        };
        let Some(inner) = whole_bold_inner(body) else {
            continue;
        };
        match drawer_for_heading(inner) {
            Ok(_) => {}
            Err(DrawerTitleRefusal::Reserved) => {
                return Err(refusal(
                    "reserved",
                    format!(
                        "cannot promote drawer `{inner}`: the title is reserved"
                    ),
                    Some("rename the drawer and retry the overwrite"),
                ));
            }
            Err(DrawerTitleRefusal::NotADrawerTitle) => {
                return Err(refusal(
                    "not_a_drawer_title",
                    format!(
                        "cannot promote `{inner}`: not a valid drawer title"
                    ),
                    Some("use a whole-bold drawer title without reserved punctuation"),
                ));
            }
            Err(DrawerTitleRefusal::EmptyDrawer) => {}
        }
    }
    Ok(())
}

fn whole_bold_inner(body: &str) -> Option<&str> {
    if split_leading_checkbox(body.trim()).0.is_some() {
        return None;
    }
    let trimmed = body.trim();
    let inner = trimmed.strip_prefix("**")?.strip_suffix("**")?;
    (!inner.is_empty()).then_some(inner)
}

fn req_mark(line: &str) -> Option<char> {
    list_item_body(line).and_then(|body| split_leading_checkbox(body).0)
}

fn is_notes_drawer_title(title: &str) -> bool {
    let key = drawer_key(title);
    key == NOTES_KEY || key == drawer_key("REQUIREMENTS")
}

fn map_drawer_span(
    span: &str,
    header_line: &str,
    sections: &mut Vec<PromotedSection>,
) -> Result<(), OverwriteRefusal> {
    let body = list_item_body(header_line).unwrap_or(header_line.trim());
    let (title, marker) = drawer_body_title(body).ok_or_else(|| {
        refusal(
            "not_a_drawer_title",
            "promoted drawer header is not a valid drawer title",
            Some("use a whole-bold drawer title and retry the overwrite"),
        )
    })?;
    let heading = heading_for_drawer(title, marker);
    let contents = drawer_contents_at_column_zero(span);
    if is_notes_drawer_title(title) {
        if contents.is_empty() {
            push_empty_section(sections, NOTES_SECTION_TITLE);
        } else {
            push_notes(sections, contents);
        }
    } else if contents.is_empty() {
        push_empty_section(sections, &heading);
    } else {
        push_section(sections, &heading, contents);
    }
    Ok(())
}

fn drawer_contents_at_column_zero(span: &str) -> String {
    let (_header, rest) = split_first_line(span);
    let rest = rest.trim_start_matches(['\r', '\n']);
    if rest.trim().is_empty() {
        return String::new();
    }
    let nested = rest
        .split_inclusive('\n')
        .find(|line| !line.trim().is_empty())
        .map(leading_indent)
        .unwrap_or_default();
    if nested.is_empty() {
        rest.to_string()
    } else {
        transplant::rebase_fragment(rest, &nested, "", &nested, "\t", false)
    }
}

fn promote_req_or_subtask(
    span: &str,
    created_date: &str,
    keep_mark: bool,
    settings: &note_tasks::NoteTaskSettings,
) -> String {
    let rebased = rebase_to_column_zero(span);
    let (first, rest) = split_first_line(&rebased);
    let mut block = promote_task_line(&first, created_date, keep_mark);
    block.push_str(rest);
    match canonicalize_new_task_block(&block, settings) {
        Some(canonical) => canonical.updated,
        None => block,
    }
}

/// Rewrite one requirement or subtask line as a `#task` row. A requirement's
/// note stamp is dropped so it never enters the new task's title.
fn promote_task_line(
    line: &str,
    created_date: &str,
    keep_mark: bool,
) -> String {
    let (logical, ending) = markdown::split_line_ending(line);
    let indent_len = logical
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indent = &logical[..indent_len];
    let Some(body) = list_item_body(logical) else {
        return line.to_string();
    };
    let (mark, rest) = split_leading_checkbox(body);
    let mark = match mark {
        Some('-') => '-',
        Some('x') => 'x',
        Some('X') => 'X',
        Some(other) if keep_mark => other,
        _ => ' ',
    };
    let has_task = body.split_whitespace().any(|token| token == "#task")
        || rest.split_whitespace().any(|token| token == "#task");
    let task_body = if has_task {
        rest.to_string()
    } else if rest.is_empty() {
        "#task".to_string()
    } else {
        format!("#task {}", strip_note_stamp(rest))
    };
    let mut rebuilt = format!("{indent}- [{mark}] {task_body}");
    if !created_date.is_empty()
        && !all_inline_fields(&rebuilt)
            .iter()
            .any(|field| field.key == "created")
    {
        let offset = task_metadata_insertion_offset(&rebuilt);
        let before = rebuilt[..offset].trim_end();
        let after = rebuilt[offset..].trim_start();
        rebuilt = if after.is_empty() {
            format!("{before} [created::{created_date}]")
        } else {
            format!("{before} [created::{created_date}] {after}")
        };
    }
    rebuilt.push_str(ending);
    rebuilt
}

fn rebase_to_column_zero(span: &str) -> String {
    let indent = span
        .split_inclusive('\n')
        .find(|line| !line.trim().is_empty())
        .map(leading_indent)
        .unwrap_or_default();
    if indent.is_empty() {
        span.to_string()
    } else {
        transplant::rebase_fragment(span, &indent, "", &indent, "\t", false)
    }
}

fn leading_indent(line: &str) -> String {
    let logical = line.trim_end_matches(['\r', '\n']);
    let len = logical
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    logical[..len].to_string()
}

fn span_bytes<'a>(
    contents: &'a str,
    spans: &[LineSpan<'_>],
    start: usize,
    end: usize,
) -> &'a str {
    if start >= spans.len() || start >= end {
        return "";
    }
    let from = if start == 0 { 0 } else { spans[start - 1].end };
    let to = spans[end.min(spans.len()) - 1].end;
    &contents[from..to]
}

fn section_key(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn push_notes(sections: &mut Vec<PromotedSection>, body: String) {
    push_section(sections, NOTES_SECTION_TITLE, body);
}

fn push_empty_section(sections: &mut Vec<PromotedSection>, title: &str) {
    let key = section_key(title);
    if sections
        .iter()
        .any(|section| section_key(&section.title) == key)
    {
        return;
    }
    sections.push(PromotedSection {
        title: title.to_string(),
        body: String::new(),
    });
}

fn push_section(
    sections: &mut Vec<PromotedSection>,
    title: &str,
    body: String,
) {
    let key = section_key(title);
    if let Some(existing) = sections
        .iter_mut()
        .find(|section| section_key(&section.title) == key)
    {
        if body.trim().is_empty() {
            return;
        }
        if !existing.body.is_empty() && !existing.body.ends_with('\n') {
            existing.body.push('\n');
        }
        existing.body.push_str(&body);
        return;
    }
    sections.push(PromotedSection {
        title: title.to_string(),
        body,
    });
}

fn assemble_promoted_project(
    skeleton: &str,
    mapped: &PromotedAnatomy,
) -> String {
    if mapped.task_blocks.is_empty() && mapped.sections.is_empty() {
        return skeleton.to_string();
    }
    let newline = if skeleton.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = skeleton.to_string();
    if !out.ends_with('\n') {
        out.push_str(newline);
    }
    for block in &mapped.task_blocks {
        out.push_str(block);
        if !block.ends_with('\n') {
            out.push_str(newline);
        }
    }
    for section in &mapped.sections {
        out.push_str(newline);
        out.push_str("## ");
        out.push_str(&section.title);
        out.push_str(newline);
        if !section.body.trim().is_empty() {
            out.push_str(newline);
            out.push_str(&section.body);
            if !section.body.ends_with('\n') {
                out.push_str(newline);
            }
        }
    }
    out
}

fn rewrite_owner_fragment(
    fragment: &str,
    mark: char,
    ref_type: &str,
    stem: &str,
    title: &str,
    hide: bool,
) -> Result<String, OverwriteRefusal> {
    let indent: String = fragment
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .collect();
    let rebased = if indent.is_empty() {
        fragment.to_string()
    } else {
        transplant::rebase_fragment(fragment, &indent, "", &indent, "\t", false)
    };
    let (first, rest) = split_first_line(&rebased);
    let ending = if first.ends_with("\r\n") {
        "\r\n"
    } else if first.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let logical = first.trim_end_matches(['\r', '\n']);
    let rewritten =
        rewrite_owner_line(logical, mark, ref_type, stem, title, hide)?;
    let mut out = rewritten;
    out.push_str(ending);
    out.push_str(rest);
    Ok(out)
}

fn split_first_line(fragment: &str) -> (String, &str) {
    match fragment.find('\n') {
        Some(index) => (fragment[..=index].to_string(), &fragment[index + 1..]),
        None => (fragment.to_string(), ""),
    }
}

fn rewrite_owner_line(
    line: &str,
    mark: char,
    ref_type: &str,
    stem: &str,
    title: &str,
    hide: bool,
) -> Result<String, OverwriteRefusal> {
    let indent_len = line
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .count();
    let indent = &line[..indent_len];
    let stripped = strip_blockquote_prefix(&line[indent_len..]);
    if task_mark(stripped).is_none() {
        return Err(refusal(
            "open_ref_without_task",
            "classic reading task line is not a task",
            Some("restore the existing reading task before overwriting"),
        ));
    }
    let fields: Vec<&str> = all_inline_fields(line)
        .into_iter()
        .map(|field| &line[field.start..field.end])
        .collect();
    let mut other_tags = Vec::new();
    let mut seen = BTreeSet::new();
    for token in line.split_whitespace() {
        if !token.starts_with('#') {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if matches!(lower.as_str(), "#task" | "#prj" | "#ref" | "#hide") {
            continue;
        }
        if seen.insert(token.to_string()) {
            other_tags.push(token.to_string());
        }
    }
    let alias = sanitize_title_alias(title);
    let mut rebuilt = format!(
        "{indent}- [{mark}] Read [[ref/{ref_type}/{stem}|{alias}]]! #task #prj #ref",
        ref_type = ref_type.trim().trim_start_matches('/'),
    );
    for tag in other_tags {
        rebuilt.push(' ');
        rebuilt.push_str(&tag);
    }
    for field in fields {
        rebuilt.push(' ');
        rebuilt.push_str(field);
    }
    if hide {
        rebuilt.push_str(" #hide");
    }
    rebuilt.push_str(" ^prj");
    Ok(rebuilt)
}

fn replace_owner_with_fragment(
    project_contents: &str,
    fragment: &str,
) -> Result<String, OverwriteRefusal> {
    let lines: Vec<&str> = project_contents.split_inclusive('\n').collect();
    let index = lines.iter().position(|line| {
        let logical = line.trim_end_matches(['\r', '\n']);
        let trimmed = logical.trim_start();
        trimmed.contains("^prj") && trimmed.contains("#prj")
    });
    let Some(index) = index else {
        return Err(refusal(
            "parent_mismatch",
            "book project skeleton is missing a ^prj owner",
            Some("retry the overwrite"),
        ));
    };
    let mut out = String::new();
    for (line_index, line) in lines.iter().enumerate() {
        if line_index == index {
            out.push_str(fragment);
            if !fragment.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    Ok(out)
}

fn planned_project_owner_subtree(
    project_contents: &str,
) -> Result<String, OverwriteRefusal> {
    let lines: Vec<&str> = project_contents.split_inclusive('\n').collect();
    let owner_line = lines.iter().position(|line| {
        let logical = line.trim_end_matches(['\r', '\n']);
        let trimmed = logical.trim_start();
        trimmed.contains("^prj") && trimmed.contains("#prj")
    });
    let Some(owner_line) = owner_line else {
        return Err(refusal(
            "parent_mismatch",
            "book project postimage is missing its ^prj owner",
            Some("retry the overwrite"),
        ));
    };
    let end = task_subtree_end(&lines, owner_line);
    Ok(lines[owner_line..end].concat())
}

fn apply_ref_note_overlay(
    contents: &str,
    book_stem: &str,
    chapters_region: &str,
    source_chapters: Option<&str>,
    clear_source_chapters: bool,
) -> String {
    let mut parsed = parse_note(contents);
    set_frontmatter_line(
        &mut parsed,
        FIELD_PARENT,
        &format!("\"[[{book_stem}]]\""),
    );
    if let Some(pointer) = source_chapters {
        let rendered =
            MarkerValue::String(pointer.to_string()).as_frontmatter_value();
        set_frontmatter_line(&mut parsed, FIELD_SOURCE_CHAPTERS, &rendered);
    } else if clear_source_chapters {
        parsed.frontmatter.retain(|entry| {
            entry.key.as_deref() != Some(FIELD_SOURCE_CHAPTERS)
        });
    }
    parsed.body =
        apply_ref_body_overlay(&parsed.body, book_stem, chapters_region);
    parsed.render_original()
}

fn set_frontmatter_line(parsed: &mut ParsedNote, key: &str, value: &str) {
    let raw = format!("{key}: {value}");
    if let Some(entry) = parsed
        .frontmatter
        .iter_mut()
        .find(|entry| entry.key.as_deref() == Some(key))
    {
        entry.raw = raw;
        return;
    }
    parsed.frontmatter.push(FrontmatterEntry {
        key: Some(key.to_string()),
        value: None,
        raw,
    });
}

fn apply_ref_body_overlay(
    body: &str,
    book_stem: &str,
    chapters_region: &str,
) -> String {
    let embed = managed_embed_line(book_stem, "prj");
    let with_embed = replace_or_insert_embed(body, &embed);
    replace_or_insert_chapters(&with_embed, chapters_region)
}

fn replace_or_insert_embed(body: &str, embed: &str) -> String {
    if let Some(found) = crate::native::ref_tasks::find_managed_embed(body) {
        return replace_line_at(body, found.line_index, embed);
    }
    insert_after_h1(body, embed)
}

fn replace_or_insert_chapters(body: &str, region: &str) -> String {
    let region = region.trim_end();
    if let Some((start, end)) = book_chapters_span(body) {
        return replace_line_span(body, start, end, region);
    }
    insert_chapters_before_highlights(body, region)
}

fn replace_line_at(body: &str, line_index: usize, replacement: &str) -> String {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == line_index {
            out.push_str(replacement);
            if !replacement.ends_with('\n') {
                let ending = if line.ends_with("\r\n") { "\r\n" } else { "\n" };
                out.push_str(ending);
            }
        } else {
            out.push_str(line);
        }
    }
    if lines.is_empty() {
        out.push_str(replacement);
        if !replacement.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn replace_line_span(
    body: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> String {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == start {
            out.push_str(replacement);
            if !replacement.ends_with('\n') {
                out.push('\n');
            }
        }
        if index >= start && index <= end {
            continue;
        }
        out.push_str(line);
    }
    out
}

fn insert_after_h1(body: &str, embed: &str) -> String {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut insert_at = 0usize;
    for (index, line) in lines.iter().enumerate() {
        let logical = line.trim_end_matches(['\r', '\n']);
        if let Some((level, _)) = crate::native::markdown::atx_heading(logical)
            && level == 1
        {
            insert_at = index + 1;
            while insert_at < lines.len()
                && lines[insert_at].trim_end_matches(['\r', '\n']).is_empty()
            {
                insert_at += 1;
            }
            break;
        }
    }
    insert_line_at(
        &lines,
        insert_at,
        embed,
        body.ends_with('\n') || !body.is_empty(),
    )
}

fn insert_chapters_before_highlights(body: &str, region: &str) -> String {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let mut insert_at = lines.len();
    for (index, line) in lines.iter().enumerate() {
        let logical = line.trim_end_matches(['\r', '\n']);
        if logical.contains("<!-- highlights:begin -->")
            || crate::native::markdown::atx_heading(logical).is_some_and(
                |(level, title)| {
                    level == 2
                        && title.trim().eq_ignore_ascii_case("highlights")
                },
            )
        {
            insert_at = index;
            break;
        }
    }
    if let Some(found) = crate::native::ref_tasks::find_managed_embed(body) {
        let mut after = found.line_index + 1;
        while after < lines.len() {
            let logical = lines[after].trim_end_matches(['\r', '\n']).trim();
            if logical.is_empty()
                || (logical.starts_with("![[") && logical.ends_with("]]"))
            {
                after += 1;
                continue;
            }
            break;
        }
        insert_at = insert_at.min(after);
    }
    insert_line_at(&lines, insert_at, region, true)
}

fn insert_line_at(
    lines: &[&str],
    insert_at: usize,
    payload: &str,
    _keep_ending: bool,
) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == insert_at {
            if !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            if !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
            out.push_str(payload);
            if !payload.ends_with('\n') {
                out.push('\n');
            }
            if !payload.ends_with("\n\n") {
                out.push('\n');
            }
        }
        out.push_str(line);
    }
    if insert_at >= lines.len() {
        if !out.ends_with('\n') && !out.is_empty() {
            out.push('\n');
        }
        if !out.ends_with("\n\n") && !out.is_empty() {
            out.push('\n');
        }
        out.push_str(payload);
        if !payload.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn required_dependency_id(
    path: &Path,
    block_id: &str,
) -> Result<String, OverwriteRefusal> {
    crate::native::task_dependencies::dependency_id(path, block_id).map_err(
        |error| {
            refusal(
                "not_in_sync",
                format!(
                    "cannot encode dependency id for {}#^{block_id}: {error}",
                    path.display()
                ),
                Some("repair the task path and retry"),
            )
        },
    )
}

fn refusal(
    code: &'static str,
    message: impl Into<String>,
    hint: Option<&str>,
) -> OverwriteRefusal {
    OverwriteRefusal::new(code, message, hint, 2)
}

/// Normalize an explicit `-s` for comparison with a chapter-derived
/// status: `in_progress` is `wip`; every other status compares as named.
fn normalize_explicit_status(status: &str) -> &str {
    match status {
        "in_progress" => "wip",
        _ => status,
    }
}

/// Refuse an explicit `-s` that chapter progress would override: compute
/// the status the planned book postimage derives (the same
/// `books::facts` derivation readers use) and require the explicit to
/// agree. A `None` derivation defers to the stored status, so any
/// explicit is allowed. Promotion and birth postimages that derive the
/// explicit status keep working; dry runs report the same refusal
/// because they share this planner.
fn refuse_derived_mismatch(
    explicit: &str,
    derived: Option<&BookDerived>,
) -> Result<(), OverwriteRefusal> {
    let Some(derived) = derived else {
        return Ok(());
    };
    if normalize_explicit_status(explicit) == derived.status {
        return Ok(());
    }
    Err(refusal(
        "book_status_derived",
        format!(
            "cannot stamp status `{explicit}` on a chaptered book that derives `{}` ({}) — a chaptered book's status follows its chapters and ^prj",
            derived.status, derived.source
        ),
        Some(
            "drop -s or pass the derived status; close or skip chapters to change it",
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::sha256;
    use super::*;
    use crate::native::books::BookBirthRequest;
    use crate::native::env::TestEnvGuard;
    use crate::native::task_dependencies::format::format_dependency_line;
    use crate::native::task_relations::format::format_links_line;
    use std::ffi::OsStr;
    use std::time::{SystemTime, UNIX_EPOCH};

    const AREA: &str = "---\ntype: \"[[area]]\"\n---\n\n# GTD\n";
    const REF_NOTE: &str = "---\ntitle: Ideas\nparent: \"[[gtd]]\"\nstatus: wip\nref_type: books\ntype: \"[[ref]]\"\n---\n\n# Ideas\n\n![[gtd#^ref-ideas]]\n\n## Highlights\n\n<!-- highlights:begin -->\n\n<!-- highlights:end -->\n";

    fn temp_vault(name: &str) -> (tempfile::TempDir, Config) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let temp = tempfile::Builder::new()
            .prefix(&format!("bob-book-overlay-{name}-{nonce}-"))
            .tempdir()
            .expect("temp");
        let vault = temp.path().to_path_buf();
        fs::create_dir_all(vault.join("ref/books")).expect("ref");
        fs::create_dir_all(vault.join("lib/books")).expect("lib");
        let config = Config::for_vault(&vault);
        (temp, config)
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, contents).expect("write");
    }

    fn authored() -> BookBirthRequest {
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("outline")
    }

    fn request_with(birth: BookBirthRequest) -> OverwriteRequest {
        let mut request = OverwriteRequest::default();
        request.book_birth = Some(birth);
        request
    }

    fn fingerprint(
        path: &str,
        contents: &str,
        block_id: &str,
    ) -> TaskFingerprint {
        let lines: Vec<&str> = contents.lines().collect();
        let needle = format!("^{block_id}");
        let line_index = lines
            .iter()
            .position(|line| line.contains(&needle))
            .unwrap_or_else(|| panic!("missing {needle} in {path}"));
        let mark = task_mark(strip_blockquote_prefix(lines[line_index]))
            .expect("task mark");
        let end = task_subtree_end(&lines, line_index);
        let segments: Vec<&str> = contents.split_inclusive('\n').collect();
        let subtree = segments[line_index..end].concat();
        TaskFingerprint {
            path: path.to_string(),
            block_id: Some(block_id.to_string()),
            line_index,
            mark,
            line: lines[line_index].to_string(),
            subtree_sha256: sha256(subtree.as_bytes()),
            subtree,
            file_sha256: sha256(contents.as_bytes()),
        }
    }

    fn gtd_parent(extra_after_task: &str, extra_siblings: &str) -> String {
        let links = format_links_line("\t", &[("[[#^other]]".into(), None)]);
        let outgoing_dep =
            format_dependency_line("\t", &["[[#^other]]".into()]);
        let inbound_dep =
            format_dependency_line("\t", &["[[#^ref-ideas]]".into()]);
        format!(
            "{AREA}\n\
             - [ ] #task #ref [[ref/books/ideas|Ideas]] [created::2026-01-01] [fresh::2026-01-02] [priority:: high] ^ref-ideas\n\
             {links}\n\
             {outgoing_dep}\n\
             \t- 2026-01-03 09:00: started the preface\n\
             {extra_after_task}\
             - [ ] related note ^other\n\
             - [ ] follow-up that depends on the reading\n\
             {inbound_dep}\n\
             {extra_siblings}"
        )
    }

    fn seed_classic(config: &Config, parent: &str) {
        write(&config.bob_dir.join("gtd.md"), parent);
        write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
        write(
            &config.bob_dir.join("scratch.md"),
            "# Scratch\n\n- 2026-01-03: see [[gtd#^ref-ideas]] in log\n\n```\nliteral [[gtd#^ref-ideas]]\n```\n",
        );
        write(
            &config.bob_dir.join("2026-01-03.md"),
            "# 2026-01-03\n\n- [ ] [[gtd#^ref-ideas]] Ideas\n",
        );
    }

    fn plan_for(
        config: &Config,
        birth: BookBirthRequest,
    ) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
        let parent = fs::read_to_string(config.bob_dir.join("gtd.md")).unwrap();
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let task = fingerprint("gtd.md", &parent, "ref-ideas");
        let request = request_with(birth);
        plan_overlay(
            config,
            &OverlayInput {
                stem: "ideas",
                title: "Ideas",
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request,
        )
    }

    fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        fn walk(
            dir: &Path,
            root: &Path,
            files: &mut BTreeMap<PathBuf, Vec<u8>>,
        ) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, files);
                } else if path.is_file() {
                    let rel = path.strip_prefix(root).unwrap().to_path_buf();
                    files.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        walk(root, root, &mut files);
        files
    }

    fn live_mentions_old_owner(contents: &str) -> bool {
        let lines: Vec<&str> = contents.lines().collect();
        let fenced =
            crate::native::markdown::fenced_lines(&lines, 0..lines.len());
        lines.iter().enumerate().any(|(index, line)| {
            if fenced.contains(&index) {
                return false;
            }
            line.contains("gtd#^ref-ideas")
                || line.contains("gtd__ref-ideas")
                || (line.contains("^ref-ideas") && !line.contains("literal"))
        })
    }

    #[test]
    fn classic_promotion_repairs_complete_postimages() {
        let (_temp, config) = temp_vault("happy");
        seed_classic(&config, &gtd_parent("", ""));
        let before = snapshot_files(&config.bob_dir);
        let overlay = plan_for(&config, authored())
            .expect("plan")
            .expect("classic overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ClassicPromotion);
        assert_eq!(overlay.source_owner, "gtd#^ref-ideas");
        assert_eq!(overlay.final_owner, "book_ideas#^prj");
        assert!(overlay
            .created_paths
            .contains(&PathBuf::from("book_ideas.md")));
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("dest postimage");
        assert!(
            dest.contains("Read [[ref/books/ideas|Ideas]]!")
                && dest.contains("#task #prj #ref")
                && dest.contains("^prj")
                && dest.contains("[created::2026-01-01]")
                && dest.contains("[fresh::2026-01-02]")
                && dest.contains("started the preface")
                && dest.contains("#hide")
                && dest.contains("## Tasks")
                && dest.contains("Chapter 1"),
            "{dest}"
        );
        let dest_lines: Vec<&str> = dest.split_inclusive('\n').collect();
        let owner = dest_lines
            .iter()
            .position(|line| {
                crate::native::collect_done::trailing_block_id_in_line(line)
                    .as_deref()
                    == Some("prj")
            })
            .expect("prj owner");
        let published =
            dest_lines[owner..task_subtree_end(&dest_lines, owner)].concat();
        assert_eq!(overlay.expected_subtree, published);
        let parent = overlay
            .postimages
            .get(Path::new("gtd.md"))
            .expect("parent postimage");
        assert!(
            !parent.contains("^ref-ideas") && parent.contains("book_ideas"),
            "{parent}"
        );
        let note = overlay
            .postimages
            .get(Path::new("ref/books/ideas.md"))
            .expect("ref postimage");
        assert!(
            note.contains("parent: \"[[book_ideas]]\"")
                && note.contains("![[book_ideas#^prj]]")
                && note.contains("## Chapters")
                && note.contains("source_chapters:"),
            "{note}"
        );
        let daily = overlay
            .postimages
            .get(Path::new("2026-01-03.md"))
            .expect("daily postimage");
        assert!(daily.contains("[[book_ideas#^prj]]"), "{daily}");
        let scratch = overlay
            .postimages
            .get(Path::new("scratch.md"))
            .expect("scratch postimage");
        assert!(
            scratch.contains("[[book_ideas#^prj]]")
                && scratch.contains("literal [[gtd#^ref-ideas]]"),
            "{scratch}"
        );
        for (path, contents) in &overlay.postimages {
            assert!(
                !live_mentions_old_owner(contents),
                "live old owner left in {}",
                path.display()
            );
        }
        assert_eq!(snapshot_files(&config.bob_dir), before);
        assert!(overlay.warnings.is_empty(), "{:?}", overlay.warnings);
    }

    #[test]
    fn empty_automatic_outline_fail_opens_with_one_warning() {
        let (_temp, config) = temp_vault("empty");
        seed_classic(&config, &gtd_parent("", ""));
        let overlay = plan_for(&config, BookBirthRequest::Automatic)
            .expect("plan")
            .expect("overlay");
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("dest");
        assert!(dest.contains("^prj") && !dest.contains("#hide"), "{dest}");
        assert_eq!(overlay.warnings.len(), 1);
        assert!(
            overlay.warnings[0].contains("no confident chapter source"),
            "{:?}",
            overlay.warnings
        );
    }

    #[test]
    fn whole_book_on_classic_keeps_existing_path() {
        let (_temp, config) = temp_vault("whole-classic");
        seed_classic(&config, &gtd_parent("", ""));
        let overlay =
            plan_for(&config, BookBirthRequest::WholeBook).expect("plan");
        assert!(overlay.is_none());
    }

    #[test]
    fn whole_book_on_chapter_project_teaches() {
        let (_temp, config) = temp_vault("whole-prj");
        write(&config.bob_dir.join("gtd.md"), AREA);
        write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj #ref [[ref/books/ideas|Ideas]] ^prj\n",
        );
        write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
        let dest =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let task = fingerprint("book_ideas.md", &dest, "prj");
        let error = plan_overlay(
            &config,
            &OverlayInput {
                stem: "ideas",
                title: "Ideas",
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request_with(BookBirthRequest::WholeBook),
        )
        .expect_err("teaching refusal");
        assert_eq!(error.code, "whole_book_conversion");
        assert!(
            error.message.contains("chaptered book project"),
            "{}",
            error.message
        );
    }

    #[test]
    fn matching_book_without_whole_book_reconciles_protected() {
        let (_temp, config) = temp_vault("match");
        write(&config.bob_dir.join("gtd.md"), AREA);
        write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj #ref [[ref/books/ideas|Ideas]] ^prj\n",
        );
        write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
        let dest =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let task = fingerprint("book_ideas.md", &dest, "prj");
        let overlay = plan_overlay(
            &config,
            &OverlayInput {
                stem: "ideas",
                title: "Ideas",
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request_with(BookBirthRequest::Automatic),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "an empty owner with no confident outline preserves instead of deferring"
        );
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "protected reconciliation keeps the project byte-identical"
        );
    }

    #[test]
    fn occupied_destination_refuses() {
        let (_temp, config) = temp_vault("collide");
        seed_classic(&config, &gtd_parent("", ""));
        write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj finish the other book ^prj\n",
        );
        let error = plan_for(&config, authored()).expect_err("collision");
        assert_eq!(error.code, "parent_mismatch");
        assert!(
            error.message.contains("already occupied"),
            "{}",
            error.message
        );
    }

    #[test]
    fn terminal_parent_refuses() {
        let (_temp, config) = temp_vault("terminal-parent");
        write(
            &config.bob_dir.join("done_home.md"),
            "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n- [x] #task #prj done home ^prj\n",
        );
        let parent = concat!(
            "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n",
            "- [ ] #task #ref [[ref/books/ideas|Ideas]] [created::2026-01-01] ^ref-ideas\n",
        );
        write(&config.bob_dir.join("gtd.md"), parent);
        write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
        let error = plan_for(&config, authored()).expect_err("terminal parent");
        assert_eq!(error.code, "parent_mismatch");
    }

    #[test]
    fn blocked_and_terminal_owners_keep_their_marks() {
        let (_temp, config) = temp_vault("marks");
        let blocked =
            gtd_parent("", "").replace("- [ ] #task #ref", "- [?] #task #ref");
        seed_classic(&config, &blocked);
        let overlay = plan_for(&config, authored())
            .expect("plan")
            .expect("overlay");
        let dest = overlay.postimages.get(Path::new("book_ideas.md")).unwrap();
        assert!(
            dest.lines()
                .any(|line| line.contains("- [?]") && line.contains("^prj")),
            "{dest}"
        );

        let (_temp, config) = temp_vault("terminal-owner");
        let terminal =
            gtd_parent("", "").replace("- [ ] #task #ref", "- [x] #task #ref");
        seed_classic(&config, &terminal);
        let parent = fs::read_to_string(config.bob_dir.join("gtd.md")).unwrap();
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let task = fingerprint("gtd.md", &parent, "ref-ideas");
        let overlay = plan_overlay(
            &config,
            &OverlayInput {
                stem: "ideas",
                title: "Ideas",
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "read",
                planned_date: "2026-01-03",
            },
            &request_with(authored()),
        )
        .expect("plan")
        .expect("overlay");
        let dest = overlay.postimages.get(Path::new("book_ideas.md")).unwrap();
        assert!(
            dest.lines()
                .any(|line| line.contains("- [x]") && line.contains("^prj")),
            "{dest}"
        );
    }

    #[test]
    fn multiple_claimants_refuse() {
        let (_temp, config) = temp_vault("multi");
        seed_classic(
            &config,
            &gtd_parent(
                "",
                "- [ ] #task #ref [[ref/books/ideas|Ideas]] ^ref-ideas-two\n",
            ),
        );
        let error = plan_for(&config, authored()).expect_err("multiple");
        assert_eq!(error.code, "multiple_open_ref_tasks");
    }

    #[test]
    fn prepare_includes_overlay_paths_in_preimages() {
        use crate::native::highlights_ref::recapture;
        use lopdf::{dictionary, Document, Object, Stream};

        let temp = tempfile::Builder::new()
            .prefix("bob-book-overlay-prepare-")
            .tempdir()
            .expect("temp");
        let vault = temp.path().join("vault");
        let state = temp.path().join("state");
        let config_home = temp.path().join("config");
        let home = temp.path().join("home");
        let lock = temp.path().join("bob_sync.lock");
        fs::create_dir_all(vault.join("lib/books")).expect("lib");
        fs::create_dir_all(vault.join("ref/books")).expect("ref");
        fs::create_dir_all(vault.join("xlib")).expect("xlib");
        fs::create_dir_all(&state).expect("state");
        fs::create_dir_all(&home).expect("home");
        fs::create_dir_all(&config_home).expect("config");
        write(
            &vault.join("gtd.md"),
            "---\ntype: \"[[area]]\"\n---\n\n# GTD\n",
        );

        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content_id =
            doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let marker = "- status: wip\n- parent: gtd\n- title: Ideas\n";
        let annot_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Text",
            "Rect" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(24),
                Object::Integer(24),
            ],
            "Contents" => super::super::super::marker::pdf_text_string(marker),
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
            "Contents" => content_id,
            "Annots" => vec![Object::Reference(annot_id)],
        });
        doc.set_object(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            },
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let pdf = vault.join("lib/books/ideas.pdf");
        doc.save(&pdf).expect("pdf");

        let _guard = TestEnvGuard::set(&[
            ("BOB_DIR", Some(vault.as_os_str())),
            ("HOME", Some(home.as_os_str())),
            ("XDG_STATE_HOME", Some(state.as_os_str())),
            ("XDG_CONFIG_HOME", Some(config_home.as_os_str())),
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-01-03 12:00:00"))),
        ]);
        let config = Config::for_vault(&vault);
        super::super::super::sync::sync_pdf(
            &config,
            &pdf,
            super::super::super::SyncOptions {
                dry_run: false,
                write_pdf: false,
                prefer: None,
                ignore_unannotated_sidecar: false,
                book_birth: Some(BookBirthRequest::WholeBook),
                birth_minute: None,
            },
        )
        .unwrap_or_else(|error| panic!("file reference: {error}"));

        git(&vault, &["init", "-q"]);
        git(&vault, &["config", "user.email", "test@example.com"]);
        git(&vault, &["config", "user.name", "Test"]);
        git(&vault, &["config", "commit.gpgsign", "false"]);
        git(&vault, &["add", "-A"]);
        git(&vault, &["commit", "-q", "-m", "file book"]);

        let index = crate::native::ref_library::build_index(
            &crate::native::ref_library::LibraryConfig {
                bob_dir: config.bob_dir.clone(),
                ref_dir: config.ref_dir.clone(),
                xlib_dir: config.xlib_dir.clone(),
            },
        )
        .expect("index");
        let outcome = recapture::preflight_for_stem(
            &config,
            &index.rows,
            "ideas",
            None,
            None,
            Some(super::super::super::force::ForceMode::Overwrite),
            "Ideas",
            recapture::StemIdentity::Title("Ideas"),
        )
        .expect("select");
        let recapture::CaptureOutcome::Overwrite(selection) = outcome else {
            panic!("expected overwrite selection, got {outcome:?}");
        };
        let member = selection.family.newest().clone();
        let mut request = OverwriteRequest::default();
        request.book_birth = Some(authored());
        request.dry_run = true;
        let plan =
            super::super::prepare(&config, &member, &request, "2026-01-03")
                .unwrap_or_else(|refusal| {
                    panic!(
                        "prepare refused {}: {}",
                        refusal.code, refusal.message
                    )
                });
        let overlay = plan.book.as_ref().expect("overlay on preflight");
        assert_eq!(overlay.mode, BookOverwriteMode::ClassicPromotion);
        assert!(
            overlay
                .touched_paths
                .iter()
                .any(|path| path == Path::new("book_ideas.md")),
            "{:?}",
            overlay.touched_paths
        );
        assert!(
            plan.bundle_preimages.iter().any(|preimage| {
                preimage.path == "book_ideas.md" && preimage.sha256.is_none()
            }),
            "{:?}",
            plan.bundle_preimages
        );
    }

    fn settled_book(
        config: &Config,
        outline_text: &str,
        project_override: Option<&str>,
        ref_extra: Option<&str>,
    ) -> (String, String) {
        use crate::native::books::plan::BookBirthPlanInput;
        let request =
            BookBirthRequest::authored(outline_text).expect("outline");
        let BookBirthRequest::Authored(outline) = request else {
            panic!("authored request");
        };
        let (pointer, bytes) =
            crate::native::books::store::plan_chapters_store("ideas", &outline)
                .expect("store");
        let store_rel = PathBuf::from(&pointer);
        if let Some(parent) = config.bob_dir.join(&store_rel).parent() {
            fs::create_dir_all(parent).expect("store parent");
        }
        fs::write(config.bob_dir.join(&store_rel), &bytes).expect("store");
        let input = BookBirthPlanInput {
            reference_stem: "ideas",
            reference_title: "Ideas",
            status: "ready",
            parent_route: "gtd",
            reading_type: "READ",
            created_date: "2026-01-01",
            created_timestamp: "2026-01-01T10:00:00-0500",
            birth_minute: None,
            ancestor_blocked: false,
            terminal: false,
            effective_outline: &outline,
            source_chapters_pointer: Some(pointer.as_str()),
        };
        let plan = crate::native::books::plan::plan_book_birth(&input)
            .expect("birth plan");
        let mut project = plan.project_contents.clone();
        if let Some(replacement) = project_override {
            project = replacement.to_string();
        }
        write(&config.bob_dir.join("book_ideas.md"), &project);
        let book_stem = "book_ideas";
        let mut ref_note = apply_ref_note_overlay(
            REF_NOTE,
            book_stem,
            &plan.ref_chapters_region,
            plan.ref_source_chapters.as_deref(),
            false,
        );
        if let Some(extra) = ref_extra {
            ref_note.push_str(extra);
        }
        write(&config.bob_dir.join("ref/books/ideas.md"), &ref_note);
        (project, ref_note)
    }

    fn seed_settled(config: &Config, outline_text: &str) {
        write(&config.bob_dir.join("gtd.md"), AREA);
        settled_book(config, outline_text, None, None);
    }

    fn plan_reconcile_for(
        config: &Config,
        birth: BookBirthRequest,
    ) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
        let dest =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let task = fingerprint("book_ideas.md", &dest, "prj");
        plan_overlay(
            config,
            &OverlayInput {
                stem: "ideas",
                title: "Ideas",
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request_with(birth),
        )
    }

    #[test]
    fn reconcile_identical_rerun_is_byte_stable() {
        let (_temp, config) = temp_vault("reconcile-identical");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let before_project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let before_ref =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        assert!(
            overlay.outline_diff.is_empty(),
            "{:?}",
            overlay.outline_diff
        );
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "identical rerun keeps the project byte-identical"
        );
        assert!(
            overlay
                .postimages
                .get(Path::new("ref/books/ideas.md"))
                .is_none(),
            "identical rerun keeps the reference byte-identical"
        );
        assert!(overlay.created_paths.is_empty());
        assert!(overlay.warnings.is_empty(), "{:?}", overlay.warnings);
        assert_eq!(before_project, before_project);
        assert_eq!(before_ref, before_ref);
    }

    #[test]
    fn reconcile_empty_project_gains_authored_chapters() {
        let (_temp, config) = temp_vault("reconcile-empty");
        write(&config.bob_dir.join("gtd.md"), AREA);
        // Empty birth: no confident outline, zero chapters.
        let empty_outline = crate::native::books::outline::BookOutline::new(
            crate::native::books::outline::OutlineSource::None,
            Vec::new(),
        );
        let (pointer, bytes) =
            crate::native::books::store::plan_chapters_store(
                "ideas",
                &empty_outline,
            )
            .expect("empty store");
        let store_rel = PathBuf::from(&pointer);
        if let Some(parent) = config.bob_dir.join(&store_rel).parent() {
            fs::create_dir_all(parent).expect("store parent");
        }
        fs::write(config.bob_dir.join(&store_rel), &bytes).expect("store");
        let input = crate::native::books::plan::BookBirthPlanInput {
            reference_stem: "ideas",
            reference_title: "Ideas",
            status: "ready",
            parent_route: "gtd",
            reading_type: "READ",
            created_date: "2026-01-01",
            created_timestamp: "2026-01-01T10:00:00-0500",
            birth_minute: None,
            ancestor_blocked: false,
            terminal: false,
            effective_outline: &empty_outline,
            source_chapters_pointer: Some(pointer.as_str()),
        };
        let plan = crate::native::books::plan::plan_book_birth(&input)
            .expect("empty birth");
        write(
            &config.bob_dir.join("book_ideas.md"),
            &plan.project_contents,
        );
        let ref_note = apply_ref_note_overlay(
            REF_NOTE,
            "book_ideas",
            &plan.ref_chapters_region,
            plan.ref_source_chapters.as_deref(),
            false,
        );
        write(&config.bob_dir.join("ref/books/ideas.md"), &ref_note);

        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("project gains chapters");
        assert!(dest.contains("Chapter 1") && dest.contains("Chapter 2"));
        assert!(dest.contains("^prj"));
        let issues = crate::native::books::maintenance::chapter_chain_issues(
            dest,
            &overlay.outline,
        );
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn reconcile_untouched_changed_outline_replaces() {
        let (_temp, config) = temp_vault("reconcile-changed");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("project replacement");
        assert!(dest.contains("Chapter 3"), "{dest}");
        assert!(
            overlay
                .outline_diff
                .iter()
                .any(|line| line.contains("added")),
            "{:?}",
            overlay.outline_diff
        );
        let issues = crate::native::books::maintenance::chapter_chain_issues(
            dest,
            &overlay.outline,
        );
        assert!(issues.is_empty(), "{issues:?}");
    }

    const CHAPTER_ONE_MINUTE: &str = "[created_at:: 2026-01-01T09:30]";

    /// Rewrite each `book_ideas.md` line `edit` returns `Some` for.
    fn edit_project_lines(
        config: &Config,
        edit: impl Fn(&str) -> Option<String>,
    ) -> String {
        let path = config.bob_dir.join("book_ideas.md");
        let project = fs::read_to_string(&path).unwrap();
        let edited: String = project
            .split_inclusive('\n')
            .map(|line| {
                let logical = line.trim_end_matches('\n');
                match edit(logical) {
                    Some(replacement) => format!("{replacement}\n"),
                    None => line.to_string(),
                }
            })
            .collect();
        write(&path, &edited);
        edited
    }

    /// A book `bob ref create` stamped at birth: the owner and the first
    /// chapter carry the birth minute.
    fn stamp_born_book(config: &Config) -> String {
        let minute = chrono::NaiveDateTime::parse_from_str(
            "2026-01-01 09:30:12",
            "%Y-%m-%d %H:%M:%S",
        )
        .unwrap();
        edit_project_lines(config, |line| {
            (line.ends_with(" ^prj") || line.ends_with(" ^ch-01")).then(|| {
                crate::native::task_instants::stamp_birth(line, Some(minute))
            })
        })
    }

    fn project_line<'a>(contents: &'a str, suffix: &str) -> &'a str {
        contents
            .lines()
            .find(|line| line.ends_with(suffix))
            .unwrap_or_else(|| panic!("no {suffix}:\n{contents}"))
    }

    #[test]
    fn reconcile_untouched_carries_the_first_chapter_birth_minute() {
        let (_temp, config) = temp_vault("reconcile-birth-minute");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let stamped = stamp_born_book(&config);
        assert!(
            project_line(&stamped, " ^ch-01").contains(&format!(
                "{CHAPTER_ONE_MINUTE} [created::2026-01-01]"
            )),
            "{stamped}"
        );

        // An identical rerun regenerates chapter 1 with its carried
        // minute, so the stamped project stays byte-identical.
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "{:?}",
            overlay.postimages.get(Path::new("book_ideas.md"))
        );

        // A changed outline regenerates the chapters: chapter 1 keeps the
        // birth minute (not the overwrite's clock), later chapters get
        // none, and the owner line stays byte for byte.
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("project replacement");
        assert!(dest.contains("Chapter 3"), "{dest}");
        assert_eq!(
            project_line(dest, " ^prj"),
            project_line(&stamped, " ^prj")
        );
        assert!(
            project_line(dest, " ^ch-01").contains(&format!(
                "{CHAPTER_ONE_MINUTE} [created::2026-01-01]"
            )),
            "{dest}"
        );
        assert_eq!(dest.matches("[created_at::").count(), 2, "{dest}");
    }

    #[test]
    fn reconcile_legacy_unstamped_book_stays_date_only() {
        let (_temp, config) = temp_vault("reconcile-birth-minute-legacy");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("project replacement");
        assert!(!dest.contains("created_at"), "{dest}");
    }

    #[test]
    fn reconcile_authored_or_invalid_companions_protect() {
        let cases: [(&str, fn(&str) -> Option<String>); 4] = [
            // On a later chapter, which is born without `created`.
            ("later", |line| {
                line.ends_with(" ^ch-02").then(|| {
                    line.replace(
                        " ^ch-02",
                        " [created_at:: 2026-01-01T09:30] ^ch-02",
                    )
                })
            }),
            // On chapter 1 but on another day than its `created`.
            ("other-day", |line| {
                line.ends_with(" ^ch-01").then(|| {
                    line.replace(
                        "[created::2026-01-01]",
                        "[created_at:: 2026-01-02T09:30] [created::2026-01-01]",
                    )
                })
            }),
            // Duplicated on chapter 1.
            ("duplicate", |line| {
                line.ends_with(" ^ch-01").then(|| {
                    line.replace(
                        "[created::2026-01-01]",
                        "[created_at:: 2026-01-01T09:30] [created_at:: 2026-01-01T09:30] [created::2026-01-01]",
                    )
                })
            }),
            // Malformed value on chapter 1.
            ("malformed", |line| {
                line.ends_with(" ^ch-01").then(|| {
                    line.replace(
                        "[created::2026-01-01]",
                        "[created_at:: 2026-01-01 09:30] [created::2026-01-01]",
                    )
                })
            }),
        ];
        for (tag, edit) in cases {
            let (_temp, config) =
                temp_vault(&format!("reconcile-birth-minute-{tag}"));
            seed_settled(&config, "Chapter 1\nChapter 2\n");
            let before = edit_project_lines(&config, edit);
            assert!(before.contains("created_at"), "{tag}: {before}");
            let overlay = plan_reconcile_for(
                &config,
                BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                    .expect("fresh"),
            )
            .expect("plan")
            .expect("reconciliation overlay");
            assert_eq!(
                overlay.mode,
                BookOverwriteMode::ReconcileProtected,
                "{tag}: {before}"
            );
            assert!(
                overlay
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("custom fields")),
                "{tag}: {:?}",
                overlay.warnings
            );
        }
    }

    #[test]
    fn reconcile_missing_bundle_preserves() {
        let (_temp, config) = temp_vault("reconcile-missing");
        write(&config.bob_dir.join("gtd.md"), AREA);
        // Project with chapters but no readable baseline pointer.
        let request =
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("old");
        let BookBirthRequest::Authored(outline) = request else {
            panic!("authored");
        };
        let input = crate::native::books::plan::BookBirthPlanInput {
            reference_stem: "ideas",
            reference_title: "Ideas",
            status: "ready",
            parent_route: "gtd",
            reading_type: "READ",
            created_date: "2026-01-01",
            created_timestamp: "2026-01-01T10:00:00-0500",
            birth_minute: None,
            ancestor_blocked: false,
            terminal: false,
            effective_outline: &outline,
            source_chapters_pointer: None,
        };
        let plan =
            crate::native::books::plan::plan_book_birth(&input).expect("birth");
        write(
            &config.bob_dir.join("book_ideas.md"),
            &plan.project_contents,
        );
        write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "missing baseline keeps the project byte-for-byte"
        );
        assert!(
            overlay
                .warnings
                .iter()
                .any(|warning| warning.contains("baseline")),
            "{:?}",
            overlay.warnings
        );
    }

    #[test]
    fn reconcile_corrupt_bundle_preserves() {
        let (_temp, config) = temp_vault("reconcile-corrupt");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        // Corrupt the stored bundle so the baseline is unverifiable.
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .unwrap();
        let pointer = parse_note(&note)
            .frontmatter
            .iter()
            .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
            .and_then(|entry| entry.value.clone())
            .and_then(|value| value.as_string().map(str::to_string))
            .expect("pointer");
        fs::write(config.bob_dir.join(&pointer), b"{ not json }")
            .expect("corrupt store");
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
    }

    #[test]
    fn reconcile_extraction_failure_preserves_chapters() {
        let (_temp, config) = temp_vault("reconcile-noconf");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let before =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let overlay = plan_reconcile_for(&config, BookBirthRequest::Automatic)
            .expect("plan")
            .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "extraction failure keeps every chapter"
        );
        assert_eq!(
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap(),
            before
        );
    }

    #[test]
    fn reconcile_progress_marks_preserve() {
        for (tag, mark) in [
            ("closed", 'x'),
            ("cancelled", '-'),
            ("in-progress", '/'),
            ("next", '*'),
        ] {
            let (_temp, config) = temp_vault(&format!("reconcile-mark-{tag}"));
            seed_settled(&config, "Chapter 1\nChapter 2\n");
            let project =
                fs::read_to_string(config.bob_dir.join("book_ideas.md"))
                    .unwrap();
            // Flip the first chapter to the progress mark.
            let mut lines: Vec<String> =
                project.lines().map(str::to_string).collect();
            let mut flipped = false;
            for line in &mut lines {
                if !flipped
                    && line.contains("^ch-01")
                    && line.contains("#chapter")
                {
                    let bytes = line.as_bytes().to_vec();
                    let mut owned = String::from_utf8(bytes).unwrap();
                    if let Some(start) = owned.find("- [") {
                        owned.replace_range(
                            start + 3..start + 4,
                            &mark.to_string(),
                        );
                        *line = owned;
                        flipped = true;
                    }
                }
            }
            assert!(flipped, "chapter line for {tag}");
            write(&config.bob_dir.join("book_ideas.md"), &lines.join("\n"));
            if !fs::read_to_string(config.bob_dir.join("book_ideas.md"))
                .unwrap()
                .ends_with('\n')
            {
                let mut contents =
                    fs::read_to_string(config.bob_dir.join("book_ideas.md"))
                        .unwrap();
                contents.push('\n');
                write(&config.bob_dir.join("book_ideas.md"), &contents);
            }
            let overlay = plan_reconcile_for(
                &config,
                BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                    .expect("fresh"),
            )
            .expect("plan")
            .expect("reconciliation overlay");
            assert_eq!(
                overlay.mode,
                BookOverwriteMode::ReconcileProtected,
                "{tag} chapters preserve progress"
            );
            assert!(
                overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
                "{tag} keeps chapter bytes"
            );
        }
    }

    #[test]
    fn reconcile_all_closed_project_preserves() {
        let (_temp, config) = temp_vault("reconcile-all-closed");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let closed = project
            .replace("- [ ] Chapter 1", "- [x] Chapter 1")
            .replace("- [?] Chapter 2", "- [x] Chapter 2");
        write(&config.bob_dir.join("book_ideas.md"), &closed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
    }

    #[test]
    fn reconcile_authored_children_preserve() {
        let (_temp, config) = temp_vault("reconcile-children");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let authored = project.replacen(
            "[[#^ch-02]]",
            "[[#^ch-02]]\n\t- [ ] authored subtask",
            1,
        );
        write(&config.bob_dir.join("book_ideas.md"), &authored);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
    }

    #[test]
    fn reconcile_extra_chapter_and_altered_chain_preserve() {
        let (_temp, config) = temp_vault("reconcile-extra");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let extra = project.replace(
            "Chapter 2 #task #chapter",
            "Chapter 2 #task #chapter\n\n- [ ] Extra authored #task #chapter ^ch-99",
        );
        write(&config.bob_dir.join("book_ideas.md"), &extra);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);

        let (_temp, config) = temp_vault("reconcile-chain");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let damaged = project.replace("[[#^ch-01]]", "[[#^ch-02]]");
        write(&config.bob_dir.join("book_ideas.md"), &damaged);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    }

    #[test]
    fn reconcile_custom_title_and_terminal_preserve() {
        let (_temp, config) = temp_vault("reconcile-title");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let renamed = project.replace("Chapter 1 #task", "My Custom #task");
        write(&config.bob_dir.join("book_ideas.md"), &renamed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);

        let (_temp, config) = temp_vault("reconcile-terminal");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let terminal = project.replacen("- [ ] Read", "- [x] Read", 1);
        write(&config.bob_dir.join("book_ideas.md"), &terminal);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    }

    #[test]
    fn reconcile_external_chapter_link_preserves() {
        let (_temp, config) = temp_vault("reconcile-external");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        write(
            &config.bob_dir.join("scratch.md"),
            "# Scratch\n\nSee [[book_ideas#^ch-02]] for the ending.\n",
        );
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nRenamed Ending\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(
            overlay
                .warnings
                .iter()
                .any(|warning| warning.contains("ch-02")),
            "{:?}",
            overlay.warnings
        );
    }

    #[test]
    fn reconcile_protected_reports_outline_diff() {
        let (_temp, config) = temp_vault("reconcile-diff");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let reference_path = config.bob_dir.join("ref/books/ideas.md");
        let prior_reference = fs::read_to_string(&reference_path).unwrap();
        let prior_pointer = parse_note(&prior_reference)
            .frontmatter
            .iter()
            .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
            .and_then(|entry| entry.value.clone())
            .and_then(|value| value.as_string().map(str::to_string))
            .expect("prior active chapter pointer");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        let progressed = project.replace("- [ ] Chapter 1", "- [x] Chapter 1");
        write(&config.bob_dir.join("book_ideas.md"), &progressed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert_eq!(
            overlay.reference_chapters_pointer.as_deref(),
            overlay.chapters_pointer.as_deref(),
            "protected work points at the newly stored source outline"
        );
        assert_eq!(overlay.read_paths, vec![PathBuf::from(&prior_pointer)]);
        assert_ne!(
            overlay.reference_chapters_pointer.as_deref(),
            Some(prior_pointer.as_str()),
            "protected work updates its active source pointer"
        );
        assert!(
            overlay
                .outline_diff
                .iter()
                .any(|line| line.contains("added")),
            "{:?}",
            overlay.outline_diff
        );
        // The catalog is re-projected from surviving tasks, not the fresh
        // outline, so no dead link is introduced.
        let reference = overlay
            .postimages
            .get(Path::new("ref/books/ideas.md"))
            .unwrap_or(&prior_reference);
        assert!(
            reference.contains("Chapter 1") && reference.contains("Chapter 2")
        );
        assert!(!reference.contains("Chapter 3"));
        let projected_pointer = parse_note(reference)
            .frontmatter
            .iter()
            .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
            .and_then(|entry| entry.value.clone())
            .and_then(|value| value.as_string().map(str::to_string));
        assert_eq!(
            projected_pointer.as_deref(),
            overlay.chapters_pointer.as_deref()
        );
    }

    #[test]
    fn splice_preserves_interleaved_tasks_prose_and_settles_hide() {
        let (_temp, config) = temp_vault("splice-gaps");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        // Interleave an ordinary task with notes and prose between chapters.
        let project_path = config.bob_dir.join("book_ideas.md");
        let before = fs::read_to_string(&project_path).unwrap();
        let with_gaps = before.replacen(
            "- [?] Chapter 2",
            "- [ ] unrelated follow-up ^other\n\t- note on unrelated\n\nProse between chapters.\n\n- [?] Chapter 2",
            1,
        );
        write(&project_path, &with_gaps);
        // Empty-to-chapter must also settle `#hide`: strip it and verify the
        // fill restores it for a no-op reconcile/sync.
        let unhidden = with_gaps.replacen(" #hide", "", 1);
        write(&project_path, &unhidden);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("untouched replacement stages the project");
        assert!(
            dest.contains("unrelated follow-up")
                && dest.contains("- note on unrelated")
                && dest.contains("Prose between chapters."),
            "intervening bytes survive replacement: {dest}"
        );
        assert!(
            dest.contains("#hide") && dest.contains("^prj"),
            "empty fill settles owner #hide: {dest}"
        );
        assert!(
            dest.contains("Chapter 3"),
            "added chapter lands while gaps survive: {dest}"
        );
    }

    #[test]
    fn splice_replaces_only_chapter_spans_and_keeps_separators() {
        use crate::native::books::plan::PlannedChapter;
        use crate::native::task_dependencies::blocks::format_blocks_line;
        let blocks =
            |next: &str| format_blocks_line("\t", &[format!("[[#^{next}]]")]);
        let depends = |prev: &str| {
            format_dependency_line("\t", &[format!("[[#^{prev}]]")])
        };
        let existing = format!(
            "---\nstatus: wip\n---\n\n- [ ] #task #prj #ref [[ideas]] #hide ^prj\n\n## Tasks\n\n\
             - [ ] Old one #task #chapter ^ch-01\n{}\n\n\
             Prose between chapters.\n\n\
             - [?] Old two #task #chapter ^ch-02\n{}\n\n\
             ## Notes\n\n- kept note\n",
            blocks("ch-02"),
            depends("ch-01"),
        );
        let planned = |id: &str,
                       title: &str,
                       dep: Option<String>,
                       next: Option<String>| {
            PlannedChapter {
                block_id: id.to_string(),
                title: title.to_string(),
                task_line: format!("- [ ] {title} #task #chapter ^{id}"),
                depends_on_line: dep,
                blocks_line: next,
            }
        };
        let fresh = [
            planned("ch-01", "New one", None, Some(blocks("ch-02"))),
            planned("ch-02", "New two", Some(depends("ch-01")), None),
        ];
        let spliced =
            splice_chapter_blocks(&existing, &fresh).expect("tasks section");
        let expected = existing
            .replace("- [ ] Old one", "- [ ] New one")
            .replace("- [?] Old two", "- [ ] New two");
        assert_eq!(spliced, expected);
    }

    #[test]
    fn custom_type_tag_and_malformed_identity_protect() {
        let (_temp, config) = temp_vault("protect-fields");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project_path = config.bob_dir.join("book_ideas.md");
        let before = fs::read_to_string(&project_path).unwrap();
        // Authored type change: READ -> STUDY must protect, not overwrite.
        let typed = before.replace("[type:: READ]", "[type:: STUDY]");
        write(&project_path, &typed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "authored type change protects"
        );
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "protected chapter bytes stay byte-for-byte"
        );

        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let before = fs::read_to_string(&project_path).unwrap();
        let tagged = before.replacen("#chapter", "#chapter #deep-read", 1);
        write(&project_path, &tagged);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "additional tags protect"
        );

        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let before = fs::read_to_string(&project_path).unwrap();
        // Malformed identity: strip the block id so the chapter is no longer
        // a proven span; the safety proof must choose protection.
        let malformed = before.replacen("^ch-01", "^", 1);
        write(&project_path, &malformed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "malformed identity protects"
        );
    }

    /// Seed a settled two-chapter book plus one consumer note, then plan an
    /// overwrite that retitles `^ch-02`.
    fn plan_retitle_with_consumer(
        label: &str,
        consumer_path: &str,
        consumer: &str,
    ) -> BookOverwriteOverlay {
        let (_temp, config) = temp_vault(&format!("links-{label}"));
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        if consumer_path == "book_ideas.md" {
            let project_path = config.bob_dir.join(consumer_path);
            let before = fs::read_to_string(&project_path).expect("project");
            let with_link = before.replacen(
                "## Tasks",
                &format!("## Tasks\n\n{consumer}\n"),
                1,
            );
            write(&project_path, &with_link);
        } else if consumer_path == "ref/books/ideas.md" {
            let reference = config.bob_dir.join(consumer_path);
            let before = fs::read_to_string(&reference).expect("reference");
            write(&reference, &format!("{before}\n{consumer}\n"));
        } else {
            write(
                &config.bob_dir.join(consumer_path),
                &format!("# Scratch\n\n{consumer}\n"),
            );
        }
        plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nRenamed Ending\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("overlay")
    }

    #[test]
    fn inbound_link_forms_protect_and_fenced_examples_do_not() {
        for (label, consumer_path, consumer) in [
            ("wikilink", "scratch.md", "See [[book_ideas#^ch-02]]."),
            (
                "aliased",
                "scratch.md",
                "See [[book_ideas#^ch-02|the end]].",
            ),
            ("embed", "scratch.md", "![[book_ideas#^ch-02]]"),
            ("md-suffix", "scratch.md", "See [[book_ideas.md#^ch-02]]."),
            (
                "subfolder",
                "notes/scratch.md",
                "See [[book_ideas#^ch-02]].",
            ),
            (
                "relative",
                "notes/scratch.md",
                "See [[../book_ideas#^ch-02|the end]].",
            ),
            ("markdown", "scratch.md", "See [end](book_ideas.md#^ch-02)."),
            (
                "relative-md",
                "notes/scratch.md",
                "See [end](../book_ideas.md#^ch-02).",
            ),
            (
                "encoded-md",
                "scratch.md",
                "See [end](book_ideas.md#%5Ech-02).",
            ),
            (
                "dependency",
                "scratch.md",
                "- [ ] follow up #task [dependsOn:: book_ideas__ch-02]",
            ),
            (
                "same-note",
                "book_ideas.md",
                "See [[#^ch-02]] for the ending.",
            ),
            (
                "reference-prose",
                "ref/books/ideas.md",
                "Highlight about [[book_ideas#^ch-02]].",
            ),
        ] {
            let overlay =
                plan_retitle_with_consumer(label, consumer_path, consumer);
            assert_eq!(
                overlay.mode,
                BookOverwriteMode::ReconcileProtected,
                "{label} consumer protects a retitle"
            );
            assert!(
                overlay
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("chapter ^ch-02 is linked")),
                "{label} warning names the chapter: {:?}",
                overlay.warnings
            );
        }
        // Literal examples are never live consumers, and the reference's own
        // generated catalog is regenerated rather than protected.
        for (label, consumer) in [
            ("fenced", "```\n[[book_ideas#^ch-02]]\n```"),
            ("inline-code", "Type `[[book_ideas#^ch-02]]` to link."),
        ] {
            let overlay =
                plan_retitle_with_consumer(label, "scratch.md", consumer);
            assert_eq!(
                overlay.mode,
                BookOverwriteMode::ReconcileUntouched,
                "{label} example is not a live consumer"
            );
        }
        let archive = plan_retitle_with_consumer(
            "archive",
            "ref_history/books/ideas__2026-12-08.md",
            "See [[book_ideas#^ch-02]].",
        );
        assert_eq!(
            archive.mode,
            BookOverwriteMode::ReconcileUntouched,
            "frozen overwrite archives are not live chapter consumers"
        );
    }

    #[test]
    fn classic_promotion_drops_note_stamps_from_new_titles_only() {
        let (_temp, config) = temp_vault("stamped-reqs");
        let parent = gtd_parent(
            "\t- [ ] *2026-12-13 15:02* — Ping Alice ^ping\n\
             \t\t- *2026-12-13 15:03* — note on requirement\n\
             \t\t- [ ] *2026-12-13 15:04* — child req\n\
             \t- [-] *2026-12-13 15:05 · 🤖 x.y.z* — signed and dropped\n\
             \t- [ ] *2026-12-13 15:06* — own subtask #task ^sub\n\
             \t- *2026-12-13 15:07* — loose note\n",
            "",
        );
        seed_classic(&config, &parent);
        let overlay = plan_for(&config, authored())
            .expect("plan")
            .expect("classic overlay");
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("dest postimage");
        let row = |needle: &str| {
            dest.lines()
                .find(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("missing {needle:?}: {dest}"))
        };
        let ping = row("Ping Alice");
        assert!(
            ping.starts_with("- [ ] #task Ping Alice [created::")
                && ping.ends_with("] ^ping"),
            "stamped requirement gets a clean title: {ping}"
        );
        assert!(
            row("signed and dropped")
                .starts_with("- [-] #task signed and dropped [created::"),
            "signed stamp is dropped too: {dest}"
        );
        assert!(
            row("own subtask")
                .starts_with("- [ ] *2026-12-13 15:06* — own subtask #task"),
            "a body that already has #task keeps its bytes: {dest}"
        );
        assert!(
            row("note on requirement")
                .ends_with("- *2026-12-13 15:03* — note on requirement")
                && row("child req")
                    .ends_with("- [ ] *2026-12-13 15:04* — child req")
                && row("loose note") == "- *2026-12-13 15:07* — loose note",
            "nested rows and loose notes keep their stamps: {dest}"
        );
    }

    #[test]
    fn classic_promotion_turns_the_answer_into_a_note() {
        let (_temp, config) = temp_vault("answer");
        let parent = gtd_parent(
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Read it twice. · [[question/twice|❓ record]]\n\
             \t\t- Skim first.\n\
             \t- [ ] outer requirement ^req-1\n",
            "",
        );
        seed_classic(&config, &parent);
        let overlay = plan_for(&config, authored())
            .expect("plan")
            .expect("classic overlay");
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("dest postimage");
        let notes = dest
            .split_once("## Notes")
            .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
            .unwrap_or("");
        assert!(
            notes.contains(
                "\n- *2026-12-22 19:30* — Read it twice. · [[question/twice|❓ record]]\n\t- Skim first.\n"
            ),
            "the answer lands in ## Notes with its details: {dest}"
        );
        assert!(!dest.contains("**ANSWER:**"), "no marker is left: {dest}");
    }

    #[test]
    fn classic_promotion_maps_owner_anatomy_one_level_out() {
        let (_temp, config) = temp_vault("anatomy");
        let parent = gtd_parent(
            "\t- [ ] outer requirement ^req-1\n\
             \t\t- note on requirement\n\
             \t\t- [ ] child req\n\
             \t- [-] dropped requirement ^drop\n\
             \t\t- **Cancel Log**\n\
             \t\t\t- 2026-01-03: changed my mind\n\
             \t- loose note with **bytes**\n\
             \t- **NOTES**\n\
             \t\t- filed already\n\
             \t- **Research**\n\
             \t\t- look this up\n\
             \t- [>] carried stub [[#^sub]]\n\
             \t- [ ] nested work #task ^sub\n\
             \t\t- subtask note\n\
             \t- [ ] drawer-first work #task ^drawer-sub\n\
             \t\t- **Future Work**\n\
             \t\t\t- later\n\
             \t\t- loose before drawer\n",
            "",
        );
        seed_classic(&config, &parent);
        write(
            &config.bob_dir.join("linked.md"),
            "# Linked\n\nSee the subtask [[gtd#^sub]].\n",
        );
        let overlay = plan_for(&config, authored())
            .expect("plan")
            .expect("classic overlay");
        let dest = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("dest postimage");
        let tasks = dest
            .split_once("## Tasks")
            .map(|(_, rest)| rest)
            .unwrap_or(dest);
        let notes = dest
            .split_once("## Notes")
            .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
            .unwrap_or("");
        let research = dest
            .split_once("## Research")
            .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
            .unwrap_or("");
        assert!(
            tasks.contains("- [ ] #task outer requirement")
                && tasks.contains("^req-1")
                && tasks.contains("- [ ] child req")
                && tasks.contains("- **Notes**")
                && tasks.contains("note on requirement"),
            "req with child reqs becomes a ## Tasks row and files its note: {dest}"
        );
        assert!(
            tasks.contains("- [-] #task dropped requirement")
                && tasks.contains("^drop")
                && tasks.contains("**Cancel Log**")
                && tasks.contains("changed my mind"),
            "dropped req keeps its Cancel Log on the promoted row: {dest}"
        );
        assert!(
            tasks.contains("- [ ] nested work #task")
                && tasks.contains("^sub")
                && tasks.contains("subtask note"),
            "anchored subtask becomes a ## Tasks row: {dest}"
        );
        let loose = tasks
            .find("loose before drawer")
            .expect("promoted loose note");
        let drawer = tasks.find("**Future Work**").expect("promoted drawer");
        assert!(loose < drawer, "promoted task children are ordered: {dest}");
        assert!(
            notes.contains("loose note with **bytes**")
                && notes.contains("filed already")
                && notes.contains("[>] carried stub")
                && notes.contains("started the preface"),
            "loose notes, NOTES, carried stubs, and the work-log note land in ## Notes: {dest}"
        );
        assert!(
            research.contains("look this up"),
            "other drawers become ## Title: {dest}"
        );
        assert!(
            overlay.expected_subtree.contains("^prj")
                && !overlay.expected_subtree.contains("outer requirement")
                && !overlay.expected_subtree.contains("loose note")
                && !overlay.expected_subtree.contains("## Notes"),
            "verification expects only the mapped ^prj owner plus managed children: {}",
            overlay.expected_subtree
        );
        let daily = overlay
            .postimages
            .get(Path::new("2026-01-03.md"))
            .expect("daily postimage");
        assert!(
            daily.contains("[[book_ideas#^prj]]"),
            "daily Task Link follows the promotion: {daily}"
        );
        let linked = overlay
            .postimages
            .get(Path::new("linked.md"))
            .expect("subtask consumer");
        assert!(
            linked.contains("[[book_ideas#^sub]]"),
            "anchored subtask consumer is repaired: {linked}"
        );
        let settled = crate::native::task_settle::SettleContext::for_vault(
            &config.bob_dir,
        )
        .settle_written_note(Path::new("book_ideas.md"), dest);
        assert!(
            !settled.changed,
            "mapped dest is already settled: {}",
            settled.contents
        );
    }

    #[test]
    fn classic_promotion_refuses_reserved_and_invalid_drawers() {
        let (_temp, config) = temp_vault("drawer-reserved");
        seed_classic(
            &config,
            &gtd_parent("\t- **Tasks**\n\t\t- would collide\n", ""),
        );
        let error = plan_for(&config, authored()).expect_err("reserved");
        assert_eq!(error.code, "reserved", "{error:?}");

        let (_temp, config) = temp_vault("drawer-invalid");
        seed_classic(
            &config,
            &gtd_parent("\t- **Title:**\n\t\t- not a drawer\n", ""),
        );
        let error = plan_for(&config, authored()).expect_err("invalid");
        assert_eq!(error.code, "not_a_drawer_title", "{error:?}");
    }

    fn plan_owner_edit(
        config: &Config,
        explicit_status: Option<&str>,
        title: &str,
    ) -> BookOverwriteOverlay {
        let dest = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
            .expect("project");
        let task = fingerprint("book_ideas.md", &dest, "prj");
        let note =
            fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
                .expect("reference");
        let mut request = request_with(
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        );
        request.explicit_status = explicit_status.map(str::to_string);
        plan_overlay(
            config,
            &OverlayInput {
                stem: "ideas",
                title,
                existing_title: "Ideas",
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request,
        )
        .expect("plan")
        .expect("overlay")
    }

    fn chapter_bytes(project: &str) -> String {
        project
            .split_once("## Tasks")
            .map(|(_, tasks)| tasks.to_string())
            .expect("tasks section")
    }

    #[test]
    fn derived_mismatch_refuses_with_teaching_error() {
        let derived = BookDerived {
            status: "wip",
            reading_state: "started",
            source: "book_chapters:1/2".to_string(),
        };
        let refusal = refuse_derived_mismatch("next", Some(&derived))
            .expect_err("a differing -s refuses");
        assert_eq!(refusal.code, "book_status_derived");
        assert_eq!(refusal.exit_code, 2);
        assert!(refusal.message.contains("wip"));
        assert!(refusal.message.contains("book_chapters:1/2"));
        assert!(refusal.message.contains("status follows its chapters"));
        assert!(refuse_derived_mismatch("wip", Some(&derived)).is_ok());
        assert!(refuse_derived_mismatch("in_progress", Some(&derived)).is_ok());
        assert!(refuse_derived_mismatch("next", None).is_ok());
    }

    #[test]
    fn explicit_owner_status_and_title_edit_without_touching_chapters() {
        let (_temp, config) = temp_vault("owner-edits");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project_path = config.bob_dir.join("book_ideas.md");
        let born = fs::read_to_string(&project_path).expect("project");

        // Explicit `-s read` finishes the owner, protects the chapters, and
        // never closes them.
        let overlay = plan_owner_edit(&config, Some("read"), "Ideas");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        let finished = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("explicit owner edit stages the project");
        let owner = finished
            .lines()
            .find(|line| line.ends_with("^prj"))
            .expect("owner line");
        // Ordinary overwrite's close stamp targets `^ref` reading lines, so
        // the `^prj` owner changes only its mark.
        assert_eq!(
            owner,
            "- [x] Read [[ref/books/ideas|Ideas]]! #task #prj #ref [type:: READ] [created::2026-01-01] #hide ^prj",
            "explicit status finishes the owner"
        );
        assert_eq!(chapter_bytes(finished), chapter_bytes(&born));
        assert_eq!(
            overlay.expected_subtree.lines().next(),
            Some(owner),
            "verification expects the edited owner"
        );

        // A born titled owner follows a real title change, like promotion
        // does (without a version suffix for a first reading).
        let overlay = plan_owner_edit(&config, None, "Ideas Revised");
        let retitled_born = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("titled born owner follows the new title");
        assert!(
            retitled_born.contains("[[ref/books/ideas|Ideas Revised]]"),
            "born alias follows the new title: {retitled_born}"
        );

        // A promoted owner's reference alias follows a real title change
        // (keeping a version suffix); chapters stay byte-for-byte.
        let promoted = born.replacen(
            "Read [[ref/books/ideas|Ideas]]!",
            "Read [[ref/books/ideas|Ideas (v2)]]!",
            1,
        );
        write(&project_path, &promoted);
        let overlay = plan_owner_edit(&config, None, "Ideas Revised");
        let retitled = overlay
            .postimages
            .get(Path::new("book_ideas.md"))
            .expect("title change stages the project");
        assert!(
            retitled.contains("[[ref/books/ideas|Ideas Revised (v2)]]"),
            "alias follows the new title: {retitled}"
        );
        assert!(
            retitled.lines().any(
                |line| line.starts_with("- [ ] ") && line.ends_with("^prj")
            ),
            "no explicit status keeps the owner mark: {retitled}"
        );
        assert_eq!(chapter_bytes(retitled), chapter_bytes(&promoted));

        // An unchanged title keeps a custom alias byte-identical.
        let custom = promoted.replacen("Ideas (v2)", "My shelf copy", 1);
        write(&project_path, &custom);
        let overlay = plan_owner_edit(&config, None, "Ideas");
        assert!(
            !overlay.postimages.contains_key(Path::new("book_ideas.md")),
            "unchanged title keeps the custom alias"
        );
    }

    #[test]
    fn reparented_book_keeps_new_parent_and_historical_store() {
        let (_temp, config) = temp_vault("reparent");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        // Reparent the promoted book to a new area; reconciliation must
        // preserve the new parent and retain the historical store pointer.
        write(&config.bob_dir.join("other.md"), AREA);
        let project_path = config.bob_dir.join("book_ideas.md");
        let before = fs::read_to_string(&project_path).unwrap();
        let reparented =
            before.replacen("parent: \"[[gtd]]\"", "parent: \"[[other]]\"", 1);
        write(&project_path, &reparented);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
        )
        .expect("plan")
        .expect("overlay");
        // Identical rerun stays byte-stable; the new parent is preserved by
        // the existing frontmatter, and no parallel recognition is added.
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "reparented identical rerun stays byte-stable"
        );
        // Progressed reparented book stays protected but keeps its store
        // history for later sync.
        let progressed =
            reparented.replacen("- [ ] Chapter 1", "- [x] Chapter 1", 1);
        write(&project_path, &progressed);
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("overlay");
        assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
        assert!(
            !overlay.read_paths.is_empty(),
            "historical store stays readable: {:?}",
            overlay.read_paths
        );
    }

    #[test]
    fn outline_diff_reports_locator_and_reorder() {
        let (_temp, config) = temp_vault("outline-diff");
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 2\nChapter 1\n").expect("swap"),
        )
        .expect("plan")
        .expect("overlay");
        assert!(
            overlay
                .outline_diff
                .iter()
                .any(|line| line.contains("reordered")),
            "reorder is explicit: {:?}",
            overlay.outline_diff
        );
        assert!(
            overlay
                .outline_diff
                .iter()
                .any(|line| line.contains("moved")),
            "moved chapters are named: {:?}",
            overlay.outline_diff
        );
    }

    fn git(vault: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(args)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
