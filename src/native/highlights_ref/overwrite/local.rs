//! Local-route overwrite reports and staged-PDF marker extraction.
//!
//! Create's Markdown, original local PDF, and same-day vault-note routes
//! own rendering into private scratch. This module turns the prepared
//! plan and executor result into the user-facing dry-run and success
//! lines those routes share.

use std::path::{Path, PathBuf};

use super::super::{
    marker,
    relate_to::{insert_json, print_preview, Preview},
    CommandError, MarkerValue, FIELD_CAPTURED, FIELD_ID, FIELD_PARENT,
    FIELD_STATUS,
};
use super::execute::{FinalMarkerMetadata, OverwriteResult};
use super::OverwritePreflight;

/// Dry-run plan for a local overwrite. No adapters, pandoc, or listen
/// run before this is printed, and it always ends with `writes: none`.
pub(in crate::native::highlights_ref) fn print_dry_run(
    plan: &OverwritePreflight,
    title: &str,
    replacing_audio: bool,
    explicit_status: Option<&str>,
    json: bool,
    book_selection: Option<&crate::native::books::BookBirthSelection>,
) {
    print_dry_run_with_source(
        plan,
        title,
        replacing_audio,
        explicit_status,
        json,
        book_selection,
        None,
        None,
    );
}

/// [`print_dry_run`] for a route that also names the saved source Markdown
/// the overwrite would point at. `files_line` is human-only and prints
/// before `writes: none`.
pub(in crate::native::highlights_ref) fn print_dry_run_with_source(
    plan: &OverwritePreflight,
    title: &str,
    replacing_audio: bool,
    explicit_status: Option<&str>,
    json: bool,
    book_selection: Option<&crate::native::books::BookBirthSelection>,
    source_markdown: Option<&str>,
    files_line: Option<&str>,
) {
    let is_book = plan.book.is_some()
        || matches!(
            book_selection,
            Some(crate::native::books::BookBirthSelection::WholeBook)
        );
    if json && is_book {
        print_book_dry_run_json(
            plan,
            title,
            replacing_audio,
            explicit_status,
            book_selection,
        );
        return;
    }
    if json && (plan.producer.is_some() || plan.relate_to.is_some()) {
        print_overwrite_json(plan, title, replacing_audio, explicit_status);
        return;
    }
    println!("ok would replace Highlights-ready PDF");
    print_overwrite_line(
        &plan.ref_type,
        &plan.member.stem,
        &final_status(plan, explicit_status),
        plan.highlights,
    );
    println!("title: {title}");
    super::super::create::print_producer_lines(plan.producer.as_ref());
    print_preview(Preview::for_overwrite(plan.relate_to.as_ref()).as_ref());
    print_archive_line(plan);
    print_task_line(
        plan,
        predicted_mark(plan, explicit_status),
        &final_status(plan, explicit_status),
        kept_closed_task(plan, explicit_status),
    );
    print_book_dry_run(plan, book_selection);
    if replacing_audio {
        println!(
            "audio: replace {}",
            plan.audio_path.as_deref().unwrap_or("companion")
        );
    } else if let Some(audio) = &plan.audio_path {
        println!(
            "audio: keep {audio} (narrates the replaced capture; add -L to re-narrate)"
        );
    } else {
        println!("audio: none");
    }
    if let Some(pointer) = source_markdown {
        println!("source_markdown: {pointer}");
    }
    if let Some(line) = files_line {
        println!("{line}");
    }
    println!("writes: none");
}

fn print_book_dry_run(
    plan: &OverwritePreflight,
    selection: Option<&crate::native::books::BookBirthSelection>,
) {
    let Some(overlay) = &plan.book else {
        if matches!(
            selection,
            Some(crate::native::books::BookBirthSelection::WholeBook)
        ) {
            println!("book overwrite: whole-book classic reading (no project)");
        }
        return;
    };
    let mode = match &overlay.mode {
        super::book::BookOverwriteMode::ClassicPromotion => "classic promotion",
        super::book::BookOverwriteMode::ReconcileUntouched => {
            "replace untouched chapters"
        }
        super::book::BookOverwriteMode::ReconcileProtected => {
            "preserve chapter progress"
        }
    };
    println!("book overwrite: {mode}");
    println!("owner: {} -> {}", overlay.source_owner, overlay.final_owner);
    // Distinguish created/changed files from unchanged inputs and reused
    // stores using the overlay's actual postimages: a path in
    // `created_paths` is new, a path in `postimages` is changed, otherwise
    // the input is unchanged (protected projects) or the store is reused.
    let project_action =
        if overlay.created_paths.contains(&overlay.destination_path) {
            "create"
        } else if overlay.postimages.contains_key(&overlay.destination_path) {
            "update"
        } else {
            "unchanged"
        };
    println!(
        "project: {} ({project_action})",
        overlay.destination_path.display(),
    );
    if overlay.mode == super::book::BookOverwriteMode::ClassicPromotion {
        println!("parent/catalog: {} (update)", overlay.source_path.display());
    } else {
        println!("parent/catalog: unchanged");
    }
    let reference_action =
        if overlay.postimages.contains_key(&overlay.reference_path) {
            "update"
        } else {
            "unchanged"
        };
    println!(
        "reference/catalog: {} ({reference_action})",
        overlay.reference_path.display()
    );
    println!(
        "chapter store: {} ({})",
        overlay.chapters_path.display(),
        if overlay.created_paths.contains(&overlay.chapters_path) {
            "create"
        } else {
            "reuse immutable bytes"
        }
    );
    match overlay.reference_chapters_pointer.as_deref() {
        Some(pointer) => println!("active chapter source: {pointer}"),
        None => println!("active chapter source: none"),
    }
    println!("writes:");
    let mut writes: Vec<(&PathBuf, &str)> = Vec::new();
    for path in overlay.postimages.keys() {
        // The chapter store bytes ride outside `postimages`; its creation
        // is reported via `created_paths` below.
        if path == &overlay.chapters_path {
            continue;
        }
        let action = if overlay.created_paths.contains(path) {
            "create"
        } else {
            "update"
        };
        writes.push((path, action));
    }
    for path in &overlay.created_paths {
        if overlay.postimages.contains_key(path) {
            continue;
        }
        writes.push((path, "create"));
    }
    writes.sort_by(|left, right| left.0.cmp(right.0));
    for (path, action) in writes {
        println!("  {action} {}", path.display());
    }
    if !overlay.read_paths.is_empty() {
        println!("read for reconciliation:");
        for path in &overlay.read_paths {
            println!("  {}", path.display());
        }
    }
    if !overlay.link_rewrites.is_empty() {
        println!("link changes:");
        for rewrite in &overlay.link_rewrites {
            println!(
                "  {}: {} -> {}",
                rewrite.path.display(),
                rewrite.old_target,
                rewrite.new_target,
            );
        }
    }
    if !overlay.outline_diff.is_empty() {
        println!("chapter changes:");
        for change in &overlay.outline_diff {
            println!("  {change}");
        }
    } else if overlay.mode == super::book::BookOverwriteMode::ReconcileProtected
    {
        println!("chapters: preserve existing task progress and authored text");
        for chapter in overlay.outline.entries.iter().filter(|entry| {
            entry.role == crate::native::books::ChapterRole::Chapter
        }) {
            println!("  {}", chapter.title);
        }
    } else {
        println!(
            "chapters: {} from the replacement outline",
            overlay.outline.story_count()
        );
        if overlay.mode == super::book::BookOverwriteMode::ClassicPromotion {
            for chapter in overlay.outline.entries.iter().filter(|entry| {
                entry.role == crate::native::books::ChapterRole::Chapter
            }) {
                println!("  {}", chapter.title);
            }
        }
    }
    for warning in &overlay.warnings {
        println!("warning: {warning}");
    }
}

fn print_overwrite_json(
    plan: &OverwritePreflight,
    title: &str,
    _replacing_audio: bool,
    explicit_status: Option<&str>,
) {
    let mut value = serde_json::json!({
        "ok": true,
        "dry_run": true,
        "overwrite": {
            "ref_type": plan.ref_type,
            "stem": plan.member.stem,
            "title": title,
            "status": final_status(plan, explicit_status),
        },
        "writes": "none",
    });
    super::super::create::insert_producer_json(
        &mut value,
        plan.producer.as_ref(),
    );
    insert_json(
        &mut value,
        Preview::for_overwrite(plan.relate_to.as_ref()).as_ref(),
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| { "{\"ok\":false}".to_string() })
    );
}

fn print_book_dry_run_json(
    plan: &OverwritePreflight,
    title: &str,
    replacing_audio: bool,
    explicit_status: Option<&str>,
    book_selection: Option<&crate::native::books::BookBirthSelection>,
) {
    let book = match (&plan.book, book_selection) {
        (Some(overlay), _) => serde_json::json!({
            "mode": match &overlay.mode {
                super::book::BookOverwriteMode::ClassicPromotion => "classic_promotion",
                super::book::BookOverwriteMode::ReconcileUntouched => "reconcile_untouched",
                super::book::BookOverwriteMode::ReconcileProtected => "reconcile_protected",
            },
            "old_owner": overlay.source_owner,
            "new_owner": overlay.final_owner,
            "project": overlay.destination_path,
            "parent_catalog": if overlay.mode
                == super::book::BookOverwriteMode::ClassicPromotion
            {
                Some(&overlay.source_path)
            } else {
                None
            },
            "reference": overlay.reference_path,
            "chapters_store": overlay.chapters_pointer,
            "chapters_store_path": overlay.chapters_path,
            "reference_chapters_store": overlay.reference_chapters_pointer,
            "created_paths": overlay.created_paths,
            "updated_paths": overlay.postimages.keys().cloned().collect::<Vec<_>>(),
            "read_paths": overlay.read_paths,
            "link_changes": overlay.link_rewrites.iter().map(|rewrite| serde_json::json!({
                "path": rewrite.path,
                "from": rewrite.old_target,
                "to": rewrite.new_target,
            })).collect::<Vec<_>>(),
            "outline_diff": overlay.outline_diff,
            "chapters": overlay.outline.entries,
            "project_contents": overlay.postimages.get(&overlay.destination_path),
            "warnings": overlay.warnings,
        }),
        (_, Some(crate::native::books::BookBirthSelection::WholeBook)) => {
            serde_json::json!({
                "mode": "whole_book",
                "project": null,
                "chapters": [],
                "warnings": [],
            })
        }
        _ => serde_json::Value::Null,
    };
    let mut value = serde_json::json!({
        "ok": true,
        "dry_run": true,
        "overwrite": {
            "ref_type": plan.ref_type,
            "stem": plan.member.stem,
            "title": title,
            "status": final_status(plan, explicit_status),
            "old_owner": {
                "path": plan.task.path,
                "block_id": plan.task.block_id,
                "mark": plan.task.mark.to_string(),
            },
            "audio": if replacing_audio {
                plan.audio_path.as_deref().map(serde_json::Value::from)
            } else {
                None
            },
        },
        "book_overwrite": book,
        "writes": "none",
    });
    super::super::create::insert_producer_json(
        &mut value,
        plan.producer.as_ref(),
    );
    insert_json(
        &mut value,
        Preview::for_overwrite(plan.relate_to.as_ref()).as_ref(),
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| "{\"ok\":false}".to_string())
    );
}

/// Success report after a verified local overwrite commit.
pub(in crate::native::highlights_ref) fn print_success(
    plan: &OverwritePreflight,
    result: &OverwriteResult,
    title: &str,
    replaced_audio: Option<&str>,
    kept_closed: bool,
) {
    print_success_report(plan, result, title, replaced_audio, kept_closed);
    print_commit_result(result);
}

/// Shared success details without the final commit line, so collection
/// output can include its part summary before printing the transaction result.
pub(in crate::native::highlights_ref) fn print_success_report(
    plan: &OverwritePreflight,
    result: &OverwriteResult,
    title: &str,
    replaced_audio: Option<&str>,
    kept_closed: bool,
) {
    println!("ok replaced Highlights-ready PDF");
    print_overwrite_line(
        &plan.ref_type,
        &plan.member.stem,
        &result.task_status,
        result.highlights,
    );
    println!("title: {title}");
    print_archive_line(plan);
    if result.task_path != plan.task.path
        || result.task_block_id != plan.task.block_id
    {
        let block = result.task_block_id.as_deref().unwrap_or("task");
        if kept_closed {
            println!(
                "task: promoted {} ^{block} [{}] {} · pass -s ready to reopen",
                result.task_path, result.task_mark, result.task_status,
            );
        } else {
            println!(
                "task: promoted {} ^{block} [{}] {}",
                result.task_path, result.task_mark, result.task_status,
            );
        }
    } else {
        print_task_line(
            plan,
            result.task_mark,
            &result.task_status,
            kept_closed,
        );
    }
    if let Some(audio) = replaced_audio {
        println!("audio: replaced {audio}");
    } else if let Some(audio) = &plan.audio_path {
        println!(
            "audio: kept {audio} (narrates the replaced capture; add -L to re-narrate)"
        );
    }
}

/// Shared final transaction status for all in-place overwrite routes.
pub(in crate::native::highlights_ref) fn print_commit_result(
    result: &OverwriteResult,
) {
    if result.push_pending {
        println!(
            "overwritten; push pending (run bob vault-sync) {}",
            result.commit_sha
        );
    } else {
        println!(
            "sync: committed {}",
            &result.commit_sha[..result.commit_sha.len().min(7)]
        );
    }
}

/// The selected reading plus its final status and highlight count.
fn print_overwrite_line(
    ref_type: &str,
    stem: &str,
    status: &str,
    highlights: u64,
) {
    let count = if highlights == 1 {
        "1 highlight".to_string()
    } else {
        format!("{highlights} highlights")
    };
    println!("overwrite: {ref_type}/{stem} ({status} · {count})");
}

/// The status the overwrite leaves behind: an explicit `-s` wins,
/// otherwise the preserved pre-overwrite status.
fn final_status(
    plan: &OverwritePreflight,
    explicit_status: Option<&str>,
) -> String {
    explicit_status
        .map(str::to_string)
        .unwrap_or_else(|| plan.status.clone())
}

/// The task mark the overwrite leaves behind, for dry-run plans.
fn predicted_mark(
    plan: &OverwritePreflight,
    explicit_status: Option<&str>,
) -> char {
    explicit_status
        .and_then(|status| super::execute::status_to_mark(status).ok())
        .unwrap_or(plan.task.mark)
}

fn print_archive_line(plan: &OverwritePreflight) {
    if let Some(annotated) = &plan.annotated {
        let link_count = annotated
            .inbound
            .files
            .iter()
            .filter(|file| file.path != Path::new(&plan.note_path))
            .map(|file| file.rewritten)
            .sum::<usize>();
        let highlight_count = if annotated.highlights == 1 {
            "1 highlight".to_string()
        } else {
            format!("{} highlights", annotated.highlights)
        };
        let links = if link_count == 1 {
            "1 highlight link".to_string()
        } else {
            format!("{link_count} highlight links")
        };
        println!(
            "earlier: {} ({highlight_count} · {links} · annotated PDF retained: {})",
            annotated.frozen.path,
            annotated.bundle.annotated_pdf_path,
        );
        for finding in &annotated.inbound.skipped_ambiguous {
            println!(
                "warning: ambiguous highlight link left unresolved in {}: {}",
                finding.file.display(),
                finding.target,
            );
        }
        for finding in &annotated.inbound.skipped_dangling_highlights {
            println!(
                "warning: dangling highlight link left unchanged in {}: {}",
                finding.file.display(),
                finding.target,
            );
        }
    } else if let Some(archive) = &plan.frozen_note {
        println!("earlier: {}", archive.path);
    } else {
        println!(
            "earlier: nothing to archive (0 highlights, no notes); git keeps the old capture"
        );
    }
}

fn print_task_line(
    plan: &OverwritePreflight,
    mark: char,
    status: &str,
    kept_closed: bool,
) {
    let block = plan.task.block_id.as_deref().unwrap_or("ref");
    if kept_closed {
        println!(
            "task: kept {} ^{block} [{mark}] {status} · pass -s ready to reopen",
            plan.task.path,
        );
    } else {
        println!("task: kept {} ^{block} [{mark}] {status}", plan.task.path,);
    }
}

/// Read final marker identity from a privately stamped overwrite PDF.
pub(in crate::native::highlights_ref) fn marker_from_pdf(
    path: &Path,
) -> Result<FinalMarkerMetadata, CommandError> {
    let marker = marker::read_pdf_marker(path)?;
    let projection = marker::parse_marker(&marker.contents)?;
    let id = projection
        .get(FIELD_ID)
        .and_then(MarkerValue::as_string)
        .unwrap_or_default()
        .to_string();
    let title = projection
        .get("title")
        .and_then(MarkerValue::as_string)
        .unwrap_or_default()
        .to_string();
    let status = projection
        .get(FIELD_STATUS)
        .and_then(MarkerValue::as_string)
        .unwrap_or_default()
        .to_string();
    let parent = projection
        .get(FIELD_PARENT)
        .and_then(MarkerValue::as_string)
        .map(str::to_string);
    let captured = projection
        .get(FIELD_CAPTURED)
        .and_then(MarkerValue::as_string)
        .map(str::to_string);
    Ok(FinalMarkerMetadata {
        id,
        title,
        status,
        parent,
        captured,
    })
}

/// Vault-relative companion destination for a requested replacement.
/// Reuses the existing episode path when one is already bound; otherwise
/// the MP3 beside the library PDF.
pub(in crate::native::highlights_ref) fn replacement_audio_destination(
    plan: &OverwritePreflight,
) -> String {
    plan.audio_path.clone().unwrap_or_else(|| {
        Path::new(&plan.pdf_path)
            .with_extension("mp3")
            .to_string_lossy()
            .replace('\\', "/")
    })
}

/// Status to stamp on the replacement PDF. An explicit `-s` wins;
/// otherwise the located task's status is preserved. A blocked overlay
/// keeps the existing live-status class (`ready`/`next`/`wip`) because
/// the marker cannot itself be `blocked`.
pub(in crate::native::highlights_ref) fn stamp_status(
    plan: &OverwritePreflight,
    explicit_status: Option<&str>,
    existing_marker_status: Option<&str>,
) -> String {
    if let Some(status) = explicit_status {
        return status.to_string();
    }
    if plan.status == "blocked" {
        return existing_marker_status
            .filter(|status| matches!(*status, "ready" | "next" | "wip"))
            .unwrap_or("ready")
            .to_string();
    }
    plan.status.clone()
}

/// True when the kept task is closed or archived and the user did not
/// pass `-s` to reopen it.
pub(in crate::native::highlights_ref) fn kept_closed_task(
    plan: &OverwritePreflight,
    explicit_status: Option<&str>,
) -> bool {
    explicit_status.is_none()
        && !plan.task_view.archived
        && matches!(plan.task.mark, 'x' | 'X' | '-')
}
