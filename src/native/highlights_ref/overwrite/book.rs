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
use crate::native::books::{
    plan::{
        book_chapters_span, book_project_basename, plan_book_birth,
        plan_parent_catalog_for_birth, status_mark, BookBirthPlanInput,
    },
    store::plan_chapters_store,
    BookBirthRequest, BookBirthSelection, BookOutline,
};
use crate::native::collect_done::{
    self, vault_relative_link_target, MovedBlockTarget, MovedBlockTargets,
};
use crate::native::config as bob_config;
use crate::native::env as bob_env;
use crate::native::parent_notes::{self, ParentError};
use crate::native::ref_tasks::{
    has_ref_token, managed_embed_line, sanitize_title_alias,
    strip_blockquote_prefix, task_mark,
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
}

/// One planned link rewrite, recorded for previews and locked replans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkRewrite {
    pub(crate) path: PathBuf,
    pub(crate) old_target: String,
    pub(crate) new_target: String,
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
    pub(crate) chapters_pointer: Option<String>,
    pub(crate) chapters_bytes: Option<Vec<u8>>,
    pub(crate) created_timestamp: String,
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) created_paths: Vec<PathBuf>,
    pub(crate) touched_paths: Vec<PathBuf>,
    pub(crate) preimages: Vec<FilePreimage>,
    pub(crate) link_rewrites: Vec<LinkRewrite>,
    pub(crate) warnings: Vec<String>,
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
    let planned =
        overlay
            .postimages
            .get(&overlay.reference_path)
            .ok_or_else(|| {
                "book promotion is missing its reference postimage".to_string()
            })?;
    let planned_note = parse_note(planned);
    let mut fresh_note = parse_note(fresh);
    for key in [FIELD_PARENT, FIELD_SOURCE_CHAPTERS] {
        let Some(entry) = planned_note
            .frontmatter
            .iter()
            .find(|entry| entry.key.as_deref() == Some(key))
            .cloned()
        else {
            continue;
        };
        if let Some(existing) = fresh_note
            .frontmatter
            .iter_mut()
            .find(|existing| existing.key.as_deref() == Some(key))
        {
            *existing = entry;
        } else {
            fresh_note.frontmatter.push(entry);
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
    Ok(fresh_note.render_original())
}

/// Inputs the overlay planner needs from overwrite preflight.
pub(super) struct OverlayInput<'a> {
    pub(super) stem: &'a str,
    pub(super) title: &'a str,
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

    match (birth_request, occupancy) {
        (BookBirthRequest::WholeBook, Occupancy::MatchingPrj) => {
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
        (BookBirthRequest::WholeBook, Occupancy::Classic) => Ok(None),
        (_, Occupancy::MatchingPrj) => Ok(None),
        (_, Occupancy::Classic) => {
            plan_classic_promotion(config, input, request, birth_request, notes)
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
    birth_request: &BookBirthRequest,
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

    let selection = selection_for(birth_request);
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
        status,
        parent_route: &parent.route,
        reading_type: &reading,
        created_date: &created_date,
        created_timestamp: &created_timestamp,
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

    let dest_used: BTreeSet<String> = birth_plan
        .chapters
        .iter()
        .map(|chapter| chapter.block_id.clone())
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

    let dest_skeleton = replace_owner_with_fragment(
        &birth_plan.project_contents,
        &repaired_fragment.contents,
    )?;
    let mut dest_contents = dest_skeleton;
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
    );
    postimages.insert(ref_path.clone(), ref_contents);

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

    let mut link_rewrites = Vec::new();
    for (old_id, new_id) in &id_map {
        link_rewrites.push(LinkRewrite {
            path: source_path.clone(),
            old_target: format!("{source_target}#^{old_id}"),
            new_target: format!("{dest_target}#^{new_id}"),
        });
    }
    link_rewrites.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.old_target.cmp(&right.old_target))
    });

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
        chapters_pointer: Some(chapters_pointer),
        chapters_bytes: Some(chapters_bytes),
        created_timestamp,
        postimages,
        created_paths,
        touched_paths,
        preimages,
        link_rewrites,
        warnings: birth_plan.warnings,
        expected_subtree,
    }))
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
    fn matching_book_without_whole_book_defers() {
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
                ref_type: "books",
                note_path: "ref/books/ideas.md",
                note_contents: &note,
                task: &task,
                status: "ready",
                planned_date: "2026-01-03",
            },
            &request_with(BookBirthRequest::Automatic),
        )
        .expect("plan");
        assert!(overlay.is_none());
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
