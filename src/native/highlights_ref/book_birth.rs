//! Guarded book-project birth: overlay, execution, and rollback.
//!
//! A missing books note that is not `--whole-book` births `book_<id>.md`
//! with a `^prj` owner, chained `#chapter` tasks, the parent Projects
//! catalog, content-addressed `chapters.json`, and a ref note that
//! embeds `![[book_<id>#^prj]]`. Classic unique `^ref-*` orphans stay
//! classic. Whole-book mode keeps the pre-feature insert.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use super::{
    reading_plan::{
        ReadingTaskAction, ReadingTaskEmbed, ReadingTaskKind, ReadingTaskPlan,
    },
    reference_mutation, source_store, CommandError, Config, Projection, Result,
    FIELD_PARENT, STATUS_ABANDONED, STATUS_READ,
};
use crate::native::books::{
    pdf_or_markdown_candidate,
    pending::{read_pending, BookBirthIdentity},
    plan::{
        book_project_basename, plan_book_birth, plan_parent_catalog_for_birth,
        BookBirthPlan, BookBirthPlanInput,
    },
    select_source,
    sources::{audible, markdown, pdf_toc},
    store::{plan_chapters_store, read_chapters_store, write_chapters_store},
    BookBirthRequest, BookBirthSelection, BookSourceKind,
};
use crate::native::config as bob_config;
use crate::native::env as bob_env;
use crate::native::lane_facts::check_reads;
use crate::native::notebooks::snapshot::VaultSnapshot;
use crate::native::parent_notes::{ParentError, ResolvedParent};
use crate::native::ref_tasks::{
    managed_embed_line, LocatedRefTask, RefTaskDiagnostic,
};
use crate::native::task_status_hooks_write::InputSnapshot;
use crate::native::vault_links::NoteIndex;

#[cfg(test)]
use std::cell::Cell;

/// Test-only injection points for partial-write recovery. Never compiled
/// into release builds and never read from a CLI flag or environment
/// variable.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BookBirthFailpoint {
    AfterChapters,
    AfterProject,
    AfterParent,
}

#[cfg(test)]
thread_local! {
    static FAILPOINT: Cell<Option<BookBirthFailpoint>> = const { Cell::new(None) };
}

#[cfg(test)]
fn failpoint_is(point: BookBirthFailpoint) -> bool {
    FAILPOINT.with(|cell| cell.get() == Some(point))
}

#[cfg(test)]
fn trip(point: BookBirthFailpoint) -> Result<()> {
    if failpoint_is(point) {
        Err(CommandError::new(format!("injected failpoint {point:?}"))
            .with_code("injected_failpoint"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn set_failpoint(point: Option<BookBirthFailpoint>) {
    FAILPOINT.with(|cell| cell.set(point));
}

/// Planned book birth carried on [`super::PdfSyncPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BookBirth {
    pub plan: BookBirthPlan,
    pub request: BookBirthRequest,
    pub selection: BookBirthSelection,
    pub identity: Option<BookBirthIdentity>,
    pub chapters_pointer: Option<String>,
    pub chapters_bytes: Option<Vec<u8>>,
    /// Unique orphan `^prj` on `book_<stem>.md`: complete missing pieces
    /// without resetting existing chapters, dates, marks, or notes.
    pub adopt_existing: bool,
    pub project_preimage: Option<Vec<u8>>,
    pub parent_preimage: Option<Vec<u8>>,
    pub chapters_preimage: Option<Vec<u8>>,
    /// Files that decided how the new project's tasks are grouped.
    pub settle_reads: Vec<InputSnapshot>,
}

/// Overlay a books birth onto the classic reading-task plan.
///
/// Returns `Ok(None)` when this PDF is not a book-project birth
/// (existing note, non-books, whole-book, or a unique classic `^ref-*`
/// orphan). Refusals set `refuse_status_parent_writes` so the existing
/// planner error path fires with no writes.
pub(super) fn overlay_book_birth(
    config: &Config,
    pdf: &Path,
    options: &super::SyncOptions,
    marker: &Projection,
    pdf_sha256: &str,
    stem: &str,
    ref_type: Option<&str>,
    note_exists: bool,
    resolved_status: Option<&str>,
    candidates: &[LocatedRefTask],
    resolver: &dyn Fn(&str) -> std::result::Result<ResolvedParent, ParentError>,
    reading_plan: &mut ReadingTaskPlan,
) -> Result<Option<BookBirth>> {
    // Title for the born `^prj` alias: marker title when present, else a
    // humanized stem. Reread `__vN` stems version the alias in the plan.
    let marker_title = marker
        .get("title")
        .and_then(super::MarkerValue::as_string)
        .map(|title| title.trim().to_string())
        .filter(|title| !title.is_empty());
    if note_exists || ref_type != Some("books") {
        return Ok(None);
    }
    let request =
        resolve_book_request(config, pdf, options, "books", stem, pdf_sha256)?;
    let (kind, selection) =
        select_book_source(config, pdf, stem, pdf_sha256, &request)?;
    let _ = kind;
    if matches!(selection, BookBirthSelection::WholeBook) {
        return Ok(None);
    }

    let occupancy = classify_book_occupancy(config, stem, candidates);
    match &occupancy {
        Occupancy::ClassicAdopt => return Ok(None),
        Occupancy::MultipleClaimants(detail) => {
            refuse(reading_plan, "multiple_open_ref_tasks", detail.clone());
            return Ok(None);
        }
        Occupancy::Collision(detail) => {
            refuse(reading_plan, "parent_mismatch", detail.clone());
            return Ok(None);
        }
        Occupancy::Absent | Occupancy::MatchingPrj => {}
    }

    let parent_hint = marker
        .get(FIELD_PARENT)
        .and_then(super::MarkerValue::as_string)
        .unwrap_or("")
        .trim()
        .to_string();
    let parent = match resolver(&parent_hint) {
        Ok(resolved) => resolved,
        Err(error) => {
            refuse(
                reading_plan,
                "parent_mismatch",
                format!(
                    "book birth needs an open area or project parent; {}",
                    error
                        .message()
                        .lines()
                        .next()
                        .unwrap_or("parent is invalid")
                ),
            );
            return Ok(None);
        }
    };

    let adopt_existing = matches!(occupancy, Occupancy::MatchingPrj);
    let Some(effective) = selection.effective_outline() else {
        return Ok(None);
    };
    let (chapters_pointer, chapters_bytes) =
        plan_chapters_store(stem, &effective).map_err(CommandError::new)?;
    // A synchronous create's one clock dates and stamps the birth; a
    // scan or drain has no producer minute and stays date-only.
    let created = options
        .birth_minute
        .unwrap_or_else(bob_env::current_datetime);
    let created_date = created.date().format("%Y-%m-%d").to_string();
    let created_timestamp =
        crate::native::capture_project_note::format_created_timestamp(
            created,
            bob_env::configured_timezone(),
        );
    let terminal =
        matches!(resolved_status, Some(STATUS_READ | STATUS_ABANDONED));
    let ancestor_blocked = ancestor_is_blocked(&config.bob_dir, &parent.route);
    let fallback_title = stem
        .rsplit_once("__v")
        .map(|(base, _)| base)
        .unwrap_or(stem)
        .replace(['_', '-'], " ");
    let title_string = marker_title.unwrap_or(fallback_title);
    let input = BookBirthPlanInput {
        reference_stem: stem,
        reference_title: &title_string,
        status: resolved_status.unwrap_or("ready"),
        parent_route: &parent.route,
        reading_type: &reading_type(),
        created_date: &created_date,
        created_timestamp: &created_timestamp,
        birth_minute: options.birth_minute,
        ancestor_blocked,
        terminal,
        effective_outline: &effective,
        source_chapters_pointer: Some(chapters_pointer.as_str()),
    };
    let mut birth_plan = plan_book_birth(&input).map_err(CommandError::new)?;

    let snapshot = VaultSnapshot::load_read_only(&config.bob_dir);
    let mut notes = BTreeMap::new();
    for (path, file) in &snapshot.files {
        if let Some(contents) = &file.contents {
            notes.insert(path.clone(), contents.clone());
        }
    }
    let parent_rel = PathBuf::from(format!("{}.md", parent.route));
    if !notes.contains_key(&parent_rel) {
        match fs::read_to_string(config.bob_dir.join(&parent_rel)) {
            Ok(contents) => {
                notes.insert(parent_rel.clone(), contents);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                refuse(
                    reading_plan,
                    "parent_mismatch",
                    format!("book birth parent {}.md is missing", parent.route),
                );
                return Ok(None);
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "read {}.md: {error}",
                    parent.route
                )));
            }
        }
    }
    let project_rel = birth_plan.project_path.clone();
    let project_abs = config.bob_dir.join(&project_rel);
    let project_preimage = match fs::read(&project_abs) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(CommandError::new(format!(
                "read {}: {error}",
                project_abs.display()
            )));
        }
    };
    let mut settle_reads = Vec::new();
    if adopt_existing {
        if let Some(existing) = project_preimage.as_ref() {
            let existing_text = String::from_utf8_lossy(existing).into_owned();
            notes.insert(project_rel.clone(), existing_text.clone());
            birth_plan.project_contents = existing_text;
        }
    } else if project_preimage.is_some() {
        refuse(
            reading_plan,
            "parent_mismatch",
            format!(
                "cannot create a book project at {}: the path is already occupied",
                birth_plan.project_basename
            ),
        );
        return Ok(None);
    } else {
        // Fresh births settle before parent planning so the overlay,
        // preview, and write all share production bytes.
        settle_reads = settle_birth_plan(config, &mut birth_plan);
    }

    let index = NoteIndex::from_paths(notes.keys().cloned());
    let today: NaiveDate = created.date();
    match plan_parent_catalog_for_birth(
        &notes,
        &index,
        today,
        &parent.route,
        &birth_plan.project_path,
        &birth_plan.project_contents,
    ) {
        Ok(stage) => {
            if let Some(stage) = &stage {
                let host = stage.host.to_string_lossy().replace('\\', "/");
                birth_plan.write_set.push(host);
                birth_plan.write_set.sort();
                birth_plan.write_set.dedup();
            }
            birth_plan.parent_catalog = stage;
        }
        Err(error) => {
            refuse(reading_plan, "parent_mismatch", error);
            return Ok(None);
        }
    }

    let parent_abs = config.bob_dir.join(&parent_rel);
    let parent_preimage = match fs::read(&parent_abs) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(CommandError::new(format!(
                "read {}: {error}",
                parent_abs.display()
            )));
        }
    };
    let chapters_abs = config.bob_dir.join(&chapters_pointer);
    let chapters_preimage = match fs::read(&chapters_abs) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(CommandError::new(format!(
                "read {}: {error}",
                chapters_abs.display()
            )));
        }
    };
    if chapters_preimage.is_some() {
        read_chapters_store(&config.bob_dir, stem, &chapters_pointer).map_err(
            |error| {
                CommandError::new(format!(
                    "damaged chapters.json at {chapters_pointer}: {error}"
                ))
            },
        )?;
    }

    let project_route = birth_plan
        .project_basename
        .strip_suffix(".md")
        .unwrap_or(&birth_plan.project_basename)
        .to_string();
    let parent_route = parent.route.clone();
    reading_plan.kind = ReadingTaskKind::Birth;
    reading_plan.action = ReadingTaskAction::BookBirth {
        project_route: project_route.clone(),
        parent_route: parent_route.clone(),
    };
    reading_plan.residence = Some(project_route.clone());
    reading_plan.embed = Some(ReadingTaskEmbed {
        target: project_route,
        block_id: "prj".to_string(),
    });
    reading_plan.refuse_status_parent_writes = false;
    for warning in &birth_plan.warnings {
        reading_plan
            .diagnostics
            .push(RefTaskDiagnostic::new("orphan_ref_task", warning.clone()));
    }

    let identity =
        BookBirthIdentity::new(&config.bob_dir, "books", stem, pdf_sha256).ok();
    Ok(Some(BookBirth {
        plan: birth_plan,
        request,
        selection,
        identity,
        chapters_pointer: Some(chapters_pointer),
        chapters_bytes: Some(chapters_bytes),
        adopt_existing,
        project_preimage,
        parent_preimage,
        chapters_preimage,
        settle_reads,
    }))
}

/// Render a v2 birth body with the owned Chapters catalog between audio
/// and Highlights: H1, embed, audio, chapters, Highlights.
pub(super) fn book_birth_body(
    title: &str,
    embed_target: &str,
    block_id: &str,
    chapters_region: &str,
    highlights: &str,
    audio: Option<&str>,
) -> String {
    let mut body = String::from("\n# ");
    body.push_str(title);
    body.push_str("\n\n");
    body.push_str(&managed_embed_line(embed_target, block_id));
    body.push_str("\n\n");
    if let Some(audio) = audio {
        body.push_str(&super::audio::audio_embed_line(audio));
        body.push_str("\n\n");
    }
    body.push_str(chapters_region.trim_end());
    body.push_str("\n\n");
    body.push_str("## Highlights\n\n");
    body.push_str(super::MANAGED_BODY_BEGIN);
    body.push_str("\n\n");
    body.push_str(highlights);
    if !highlights.is_empty() && !highlights.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(super::MANAGED_BODY_END);
    body.push('\n');
    body
}

/// Execute the planned book-project writes: chapters.json, project, then
/// parent catalog. Marker and ref-note writes stay with the shared v2
/// executor so a later failure retries by adopting the unique `^prj`.
pub(super) fn execute_book_birth(
    config: &Config,
    birth: &BookBirth,
) -> Result<super::reading_execute::ReadingTaskExecution> {
    let project_rel = &birth.plan.project_path;
    let project_abs = config.bob_dir.join(project_rel);
    let parent_abs = birth
        .plan
        .parent_catalog
        .as_ref()
        .map(|stage| config.bob_dir.join(&stage.host));
    let chapters_abs = birth
        .chapters_pointer
        .as_ref()
        .map(|pointer| config.bob_dir.join(pointer));

    revalidate_preimage(
        &project_abs,
        birth.project_preimage.as_deref(),
        "book project",
    )?;
    if let Some(chapters_abs) = chapters_abs.as_ref() {
        revalidate_preimage(
            chapters_abs,
            birth.chapters_preimage.as_deref(),
            "chapters.json",
        )?;
    }
    check_reads(&birth.settle_reads).map_err(|error| {
        CommandError::new(format!("{}; refusing book birth", error.message))
    })?;

    let mut staged: Vec<StagedWrite> = Vec::new();
    let result = (|| {
        if let (Some(pointer), Some(bytes)) =
            (&birth.chapters_pointer, &birth.chapters_bytes)
        {
            let written = write_chapters_store(
                &config.bob_dir,
                birth_stem_from_pointer(pointer).unwrap_or("book"),
                birth.selection.effective_outline().as_ref().ok_or_else(
                    || {
                        CommandError::new(
                            "book birth is missing an effective outline",
                        )
                    },
                )?,
            )
            .map_err(CommandError::new)?;
            if written.bytes != *bytes || written.pointer != *pointer {
                return Err(CommandError::new(
                    "chapters.json pointer changed between plan and write",
                ));
            }
            if !written.reused {
                staged.push(StagedWrite {
                    path: config.bob_dir.join(pointer),
                    before: birth.chapters_preimage.clone(),
                    after: written.bytes.clone(),
                });
            }
        }
        #[cfg(test)]
        trip(BookBirthFailpoint::AfterChapters)?;

        let skip_project = birth.adopt_existing
            && birth.project_preimage.as_deref()
                == Some(birth.plan.project_contents.as_bytes());
        if !skip_project {
            super::atomic_write(&project_abs, &birth.plan.project_contents)?;
            staged.push(StagedWrite {
                path: project_abs.clone(),
                before: birth.project_preimage.clone(),
                after: birth.plan.project_contents.as_bytes().to_vec(),
            });
        }
        #[cfg(test)]
        trip(BookBirthFailpoint::AfterProject)?;

        if let (Some(stage), Some(parent_abs)) =
            (birth.plan.parent_catalog.as_ref(), parent_abs.as_ref())
        {
            let live = match fs::read(parent_abs) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    None
                }
                Err(error) => {
                    return Err(CommandError::new(format!(
                        "read parent catalog {}: {error}",
                        parent_abs.display()
                    )));
                }
            };
            let after = if live.as_deref() == birth.parent_preimage.as_deref() {
                Some(stage.after.clone())
            } else {
                rebase_parent_catalog(birth, live.as_deref())?
            };
            if let Some(after) = after
                && live.as_deref() != Some(after.as_bytes())
            {
                super::atomic_write(parent_abs, &after)?;
                staged.push(StagedWrite {
                    path: parent_abs.clone(),
                    before: live,
                    after: after.into_bytes(),
                });
            }
        }
        #[cfg(test)]
        trip(BookBirthFailpoint::AfterParent)?;
        Ok(())
    })();

    if let Err(error) = result {
        rollback_staged(&staged);
        return Err(error);
    }
    // Pending intent survives the project/parent writes: the shared
    // per-PDF executor clears it only after the reference note and marker
    // are written, so a later failure retries with the same choice.

    Ok(super::reading_execute::ReadingTaskExecution {
        destination: project_abs,
        block_id: "prj".to_string(),
        task_line: birth.plan.project_task_line.clone(),
        action: super::reading_execute::ReadingTaskExecutionAction::Inserted,
    })
}

/// Preview ID for a book birth is always `prj`.
pub(super) fn book_birth_preview_id() -> &'static str {
    "prj"
}

/// Settle a fresh birth through the production note-local settler so
/// previews, JSON, and writes all show the same settled bytes. Adopted
/// projects keep their existing bytes and are never re-settled. When the
/// settled project line changes, the plan's task lines follow the written
/// bytes. Returns the files that decided the grouping.
fn settle_birth_plan(
    config: &Config,
    plan: &mut BookBirthPlan,
) -> Vec<InputSnapshot> {
    let settle =
        crate::native::task_settle::SettleContext::for_vault(&config.bob_dir);
    let settled =
        settle.settle_written_note(&plan.project_path, &plan.project_contents);
    if !settled.changed {
        return settle.reads();
    }
    plan.project_contents = settled.contents.clone();
    for line in settled.contents.lines() {
        if line.contains("^prj") {
            plan.project_task_line = line.to_string();
            break;
        }
    }
    for chapter in plan.chapters.iter_mut() {
        let needle = format!(" ^{}", chapter.block_id);
        if let Some(line) =
            settled.contents.lines().find(|line| line.contains(&needle))
        {
            chapter.task_line = line.to_string();
        }
    }
    settle.reads()
}

/// Read-only dry-run preview of the full birth plan for `bob ref create`.
/// Mirrors the overlay's checks (project occupancy, parent presence, and
/// parent catalog health) without writing the vault, queue intent, or the
/// chapter store, so preview failures match write failures. `None` plan
/// means whole-book mode: the classic reading task, no chapter project.
pub(super) struct BookBirthPreview {
    pub selection: BookBirthSelection,
    pub plan: Option<BookBirthPlan>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn preview_book_birth_for_create(
    config: &Config,
    stem: &str,
    title: &str,
    request: Option<&BookBirthRequest>,
    kind: BookSourceKind,
    audible: Option<&crate::native::books::BookOutline>,
    pdf: Option<&crate::native::books::BookOutline>,
    parent_route: &str,
    status: &str,
    birth_minute: Option<chrono::NaiveDateTime>,
) -> Result<BookBirthPreview> {
    let request = request.cloned().unwrap_or(BookBirthRequest::Automatic);
    request.validate().map_err(CommandError::new)?;
    let selection = select_source(&request, kind, audible, pdf)
        .map_err(CommandError::new)?;
    if matches!(selection, BookBirthSelection::WholeBook) {
        return Ok(BookBirthPreview {
            selection,
            plan: None,
        });
    }
    let effective = selection.effective_outline().ok_or_else(|| {
        CommandError::new("book birth is missing an effective outline")
    })?;
    let (chapters_pointer, _) =
        plan_chapters_store(stem, &effective).map_err(CommandError::new)?;
    // The preview shares the create's one clock, so it shows the bytes
    // the write would stamp.
    let created = birth_minute.unwrap_or_else(bob_env::current_datetime);
    let created_date = created.date().format("%Y-%m-%d").to_string();
    let created_timestamp =
        crate::native::capture_project_note::format_created_timestamp(
            created,
            bob_env::configured_timezone(),
        );
    let terminal = matches!(status, STATUS_READ | STATUS_ABANDONED);
    let ancestor_blocked = ancestor_is_blocked(&config.bob_dir, parent_route);
    let reading = reading_type();
    let input = BookBirthPlanInput {
        reference_stem: stem,
        reference_title: title,
        status,
        parent_route,
        reading_type: &reading,
        created_date: &created_date,
        created_timestamp: &created_timestamp,
        birth_minute,
        ancestor_blocked,
        terminal,
        effective_outline: &effective,
        source_chapters_pointer: Some(chapters_pointer.as_str()),
    };
    let mut birth_plan = plan_book_birth(&input).map_err(CommandError::new)?;

    // Mirror the overlay's occupancy check: an unrelated occupant refuses
    // with the same message, while a project that already owns the stem
    // previews the adoption instead of a duplicate birth.
    let project_rel = birth_plan.project_path.clone();
    let project_abs = config.bob_dir.join(&project_rel);
    let adopted = match fs::read(&project_abs) {
        Ok(bytes) => {
            let existing = String::from_utf8_lossy(&bytes).into_owned();
            if project_owns_stem(&existing, stem) {
                birth_plan.project_contents = existing;
                true
            } else {
                return Err(CommandError::new(format!(
                    "cannot create a book project at {}: the path is already occupied",
                    birth_plan.project_basename
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(CommandError::new(format!(
                "read {}: {error}",
                project_abs.display()
            )));
        }
    };
    if !adopted {
        settle_birth_plan(config, &mut birth_plan);
    }

    // Mirror the overlay's parent load and catalog staging over a
    // read-only snapshot: a missing parent or damaged catalog fails the
    // preview exactly where a write would fail.
    let snapshot = VaultSnapshot::load_read_only(&config.bob_dir);
    let mut notes = BTreeMap::new();
    for (path, file) in &snapshot.files {
        if let Some(contents) = &file.contents {
            notes.insert(path.clone(), contents.clone());
        }
    }
    let parent_rel = PathBuf::from(format!("{parent_route}.md"));
    if !notes.contains_key(&parent_rel) {
        match fs::read_to_string(config.bob_dir.join(&parent_rel)) {
            Ok(contents) => {
                notes.insert(parent_rel.clone(), contents);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(CommandError::new(format!(
                    "book birth parent {parent_route}.md is missing"
                )));
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "read {parent_route}.md: {error}"
                )));
            }
        }
    }
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let today: NaiveDate = created.date();
    match plan_parent_catalog_for_birth(
        &notes,
        &index,
        today,
        parent_route,
        &birth_plan.project_path,
        &birth_plan.project_contents,
    ) {
        Ok(stage) => {
            if let Some(stage) = &stage {
                let host = stage.host.to_string_lossy().replace('\\', "/");
                birth_plan.write_set.push(host);
                birth_plan.write_set.sort();
                birth_plan.write_set.dedup();
            }
            birth_plan.parent_catalog = stage;
        }
        Err(error) => return Err(CommandError::new(error)),
    }
    Ok(BookBirthPreview {
        selection,
        plan: Some(birth_plan),
    })
}

fn resolve_book_request(
    config: &Config,
    _pdf: &Path,
    options: &super::SyncOptions,
    ref_type: &str,
    stem: &str,
    pdf_sha256: &str,
) -> Result<BookBirthRequest> {
    if let Some(request) = options.book_birth.clone() {
        request.validate().map_err(CommandError::new)?;
        return Ok(request);
    }
    let Ok(identity) =
        BookBirthIdentity::new(&config.bob_dir, ref_type, stem, pdf_sha256)
    else {
        return Ok(BookBirthRequest::Automatic);
    };
    match read_pending(&identity) {
        Ok(Some(request)) => Ok(request),
        Ok(None) => Ok(BookBirthRequest::Automatic),
        Err(error) => Err(CommandError::new(error)),
    }
}

fn select_book_source(
    config: &Config,
    pdf: &Path,
    stem: &str,
    pdf_sha256: &str,
    request: &BookBirthRequest,
) -> Result<(BookSourceKind, BookBirthSelection)> {
    let kind = book_source_kind(config, pdf, stem, pdf_sha256);
    let audible_outline = match kind {
        BookSourceKind::Audible => {
            load_audible_outline(config, stem, pdf_sha256)
        }
        _ => None,
    };
    let pdf_outline = match kind {
        BookSourceKind::Pdf => Some(pdf_toc::from_pdf_path(pdf)),
        _ => None,
    };
    let markdown_outline = match kind {
        BookSourceKind::Pdf => load_markdown_outline(config, stem, pdf_sha256),
        _ => None,
    };
    let (selection_kind, candidate) = if kind == BookSourceKind::Pdf {
        pdf_or_markdown_candidate(
            pdf_outline.as_ref(),
            markdown_outline.as_ref(),
        )
    } else {
        (kind, None)
    };
    let selection = select_source(
        request,
        selection_kind,
        audible_outline.as_ref(),
        candidate,
    )
    .map_err(CommandError::new)?;
    Ok((kind, selection))
}

fn load_markdown_outline(
    config: &Config,
    stem: &str,
    pdf_sha256: &str,
) -> Option<crate::native::books::BookOutline> {
    let pointer = source_store::find_birth_store(
        &config.bob_dir,
        "books",
        stem,
        pdf_sha256,
    )?;
    let stored = source_store::read_store(&config.bob_dir, &pointer);
    let catalog = stored.catalog?;
    if !matches!(
        catalog.route.as_str(),
        "markdown" | "plain_note" | "note_snapshot"
    ) {
        return None;
    }
    let text = String::from_utf8(stored.bytes?).ok()?;
    Some(markdown::from_markdown(&text))
}

fn book_source_kind(
    config: &Config,
    pdf: &Path,
    stem: &str,
    pdf_sha256: &str,
) -> BookSourceKind {
    if let Some(pointer) = source_store::find_birth_store(
        &config.bob_dir,
        "books",
        stem,
        pdf_sha256,
    ) {
        let abs = config.bob_dir.join(&pointer);
        if abs
            .parent()
            .is_some_and(|dir| dir.join("audible.json").is_file())
        {
            return BookSourceKind::Audible;
        }
    }
    if pdf
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        BookSourceKind::Pdf
    } else {
        BookSourceKind::Other
    }
}

fn load_audible_outline(
    config: &Config,
    stem: &str,
    pdf_sha256: &str,
) -> Option<crate::native::books::BookOutline> {
    let pointer = source_store::find_birth_store(
        &config.bob_dir,
        "books",
        stem,
        pdf_sha256,
    )?;
    let abs = config.bob_dir.join(&pointer);
    let audible_path = abs.parent()?.join("audible.json");
    let body = fs::read_to_string(audible_path).ok()?;
    audible::from_json(&body)
}

#[derive(Debug)]
enum Occupancy {
    Absent,
    MatchingPrj,
    ClassicAdopt,
    MultipleClaimants(String),
    Collision(String),
}

fn classify_book_occupancy(
    config: &Config,
    stem: &str,
    candidates: &[LocatedRefTask],
) -> Occupancy {
    let basename = book_project_basename(stem);
    let project_rel = basename.replace('\\', "/");
    let open: Vec<&LocatedRefTask> =
        candidates.iter().filter(|task| !task.archived).collect();
    if open.len() > 1 {
        return Occupancy::MultipleClaimants(format!(
            "multiple open reading tasks claim {stem}; refusing a second owner"
        ));
    }
    if let Some(task) = open.first() {
        let is_prj = task.block_id.as_deref() == Some("prj")
            && task.path.replace('\\', "/") == project_rel;
        if is_prj {
            return Occupancy::MatchingPrj;
        }
        return Occupancy::ClassicAdopt;
    }

    let path = config.bob_dir.join(&basename);
    match fs::read_to_string(&path) {
        Ok(contents) => {
            if project_owns_stem(&contents, stem) {
                Occupancy::MatchingPrj
            } else {
                Occupancy::Collision(format!(
                    "cannot create a book project at {basename}: the path is already occupied"
                ))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Occupancy::Absent
        }
        Err(_) => Occupancy::Collision(format!(
            "cannot create a book project at {basename}: the path is unreadable"
        )),
    }
}

fn project_owns_stem(contents: &str, stem: &str) -> bool {
    contents.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.contains("#prj")
            && trimmed.contains("^prj")
            && (trimmed.contains(&format!("[[{stem}]]"))
                || trimmed.contains(&format!("[[{stem}|")))
    })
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

fn refuse(plan: &mut ReadingTaskPlan, code: &'static str, detail: String) {
    plan.kind = ReadingTaskKind::Refused;
    plan.action = ReadingTaskAction::NoWrite;
    plan.residence = None;
    plan.embed = None;
    plan.refuse_status_parent_writes = true;
    plan.diagnostics.push(RefTaskDiagnostic::new(code, detail));
}

/// Re-plan the parent catalog against live host bytes so a sibling book
/// birth in the same scan can land. Authored or damaged host edits still
/// refuse through the shared catalog planner.
fn rebase_parent_catalog(
    birth: &BookBirth,
    live: Option<&[u8]>,
) -> Result<Option<String>> {
    let Some(stage) = birth.plan.parent_catalog.as_ref() else {
        return Ok(None);
    };
    let parent_route = stage
        .host
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| {
            CommandError::new(format!(
                "book birth parent {} has no UTF-8 stem",
                stage.host.display()
            ))
        })?;
    let mut notes = BTreeMap::new();
    if let Some(bytes) = live {
        notes.insert(
            stage.host.clone(),
            String::from_utf8_lossy(bytes).into_owned(),
        );
    }
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let today: NaiveDate = bob_env::current_datetime().date();
    match plan_parent_catalog_for_birth(
        &notes,
        &index,
        today,
        parent_route,
        &birth.plan.project_path,
        &birth.plan.project_contents,
    ) {
        Ok(stage) => Ok(stage.map(|stage| stage.after)),
        Err(error) => Err(CommandError::new(error)),
    }
}

fn revalidate_preimage(
    path: &Path,
    expected: Option<&[u8]>,
    kind: &str,
) -> Result<()> {
    match (fs::read(path), expected) {
        (Ok(current), Some(expected)) if current == expected => Ok(()),
        (Err(error), None) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(())
        }
        (Ok(_), None) => Err(CommandError::new(format!(
            "{kind} {} appeared after planning; refusing book birth",
            path.display()
        ))),
        (Ok(_), Some(_)) => Err(CommandError::new(format!(
            "{kind} {} changed after planning; refusing book birth",
            path.display()
        ))),
        (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(CommandError::new(format!(
                "{kind} {} disappeared after planning; refusing book birth",
                path.display()
            )))
        }
        (Err(error), _) => Err(CommandError::new(format!(
            "read {kind} {}: {error}",
            path.display()
        ))),
    }
}

struct StagedWrite {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

fn rollback_staged(writes: &[StagedWrite]) {
    for write in writes.iter().rev() {
        match &write.before {
            None => match fs::read(&write.path) {
                Ok(current) if current == write.after => {
                    let _ = fs::remove_file(&write.path);
                }
                _ => {}
            },
            Some(before) => {
                let _ = reference_mutation::restore_bytes_if_uncontended(
                    &write.path,
                    before,
                    Some(&write.after),
                    "book birth",
                );
            }
        }
    }
}

fn birth_stem_from_pointer(pointer: &str) -> Option<&str> {
    let name = Path::new(pointer).parent()?.file_name()?.to_str()?;
    name.rsplit_once("--").map(|(stem, _)| stem)
}

/// Persist explicit book-birth intent before a queued hand-off. Automatic
/// selection leaves no record (a missing record means automatic). A failed
/// write must not report a safely queued create.
pub(super) fn persist_pending_intent(
    config: &Config,
    pdf: &Path,
    request: &BookBirthRequest,
) -> Result<()> {
    if matches!(request, BookBirthRequest::Automatic) {
        return Ok(());
    }
    let meta = super::pdf_path_metadata(config, pdf)?;
    let Some(ref_type) = meta.ref_type.as_deref() else {
        return Ok(());
    };
    if ref_type != "books" {
        return Ok(());
    }
    let stem =
        pdf.file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                CommandError::new(format!(
                    "book birth PDF has no UTF-8 stem: {}",
                    pdf.display()
                ))
            })?;
    let sha = super::sha256_file(pdf)?;
    let identity =
        BookBirthIdentity::new(&config.bob_dir, ref_type, stem, &sha)
            .map_err(CommandError::new)?;
    crate::native::books::pending::write_pending(&identity, request)
        .map_err(CommandError::new)?;
    Ok(())
}

/// Drop durable intent only after a verified successful birth.
pub(super) fn clear_pending_intent(config: &Config, pdf: &Path) -> Result<()> {
    let meta = super::pdf_path_metadata(config, pdf)?;
    let Some(ref_type) = meta.ref_type.as_deref() else {
        return Ok(());
    };
    if ref_type != "books" {
        return Ok(());
    }
    let Some(stem) = pdf.file_stem().and_then(|stem| stem.to_str()) else {
        return Ok(());
    };
    let Ok(sha) = super::sha256_file(pdf) else {
        return Ok(());
    };
    let Ok(identity) =
        BookBirthIdentity::new(&config.bob_dir, ref_type, stem, &sha)
    else {
        return Ok(());
    };
    crate::native::books::pending::remove_pending(&identity)
        .map_err(CommandError::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::{ChapterRole, OutlineSource};

    fn authored_three() -> BookBirthRequest {
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3")
            .expect("authored")
    }

    #[test]
    fn whole_book_selection_is_not_a_project_birth() {
        let selection = select_source(
            &BookBirthRequest::WholeBook,
            BookSourceKind::Pdf,
            None,
            None,
        )
        .expect("whole book");
        assert!(matches!(selection, BookBirthSelection::WholeBook));
        assert!(selection.effective_outline().is_none());
    }

    #[test]
    fn authored_effective_outline_allocates_chapter_ids() {
        let request = authored_three();
        let selection =
            select_source(&request, BookSourceKind::Other, None, None)
                .expect("authored");
        let outline = selection.effective_outline().expect("outline");
        assert!(outline.confident);
        assert_eq!(outline.source, OutlineSource::Authored);
        assert_eq!(outline.entries.len(), 3);
        assert_eq!(outline.entries[0].role, ChapterRole::Chapter);
    }
}
