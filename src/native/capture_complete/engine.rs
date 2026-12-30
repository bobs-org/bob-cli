use std::path::Path;
use std::{collections::BTreeMap, time::Duration};

use super::{
    candidates::{
        active_task_candidates, apply_relationship_picker,
        blocked_task_candidates, dependency_candidates, disable_label_rows,
        link_candidates, note_goto_candidates, relation_candidates,
        relation_label_suggestions, route_candidates, scoped_route_candidates,
        scoped_route_query, task_candidates, task_complete_candidates,
        task_goto_candidates, task_link_candidates, task_parent_candidates,
        TaskSearch,
    },
    draft_candidates::LinkScope,
    model::{
        Candidates, CaptureCompleteResult, CompleteError, CompletionOwner,
        CompletionRelation, DrawerTarget, GotoScope, OverrideCompletion,
        PickerDescriptor, PickerKind, PickerScope, Replacement,
        WorkLogCandidate, SCHEMA_VERSION,
    },
    pomodoros::{apply_bare_start_name_replacements, running_pomodoro_session},
    relationship_owner::{is_relationship, residence, PickerDraft},
};
use crate::native::{
    capture, capture_active_tasks, capture_block_ids, capture_dependency_tasks,
    capture_language::{
        self, CompletionContext, DependencyTarget, DependencyTargetKind,
        RelationDirection,
    },
    capture_links, capture_record, capture_task_wikilinks,
    log_history::{self, LogKind},
    pomodoro,
};

const MAX_WORK_LOG_CANDIDATES: usize = 8;
const WORK_LOG_MIN_QUERY_CHARS: usize = 2;

/// `true` when `cursor` sits in Work Log text: a bullet line or an inline
/// entry on the close line. Block-link completion is suppressed there
/// because entries reject block links, while note and heading completion
/// keeps working.
pub(super) fn cursor_in_close_log_text(raw_text: &str, cursor: usize) -> bool {
    capture_language::cursor_in_close_log_text(raw_text, cursor)
}

pub(super) struct CompleteRequest<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) raw_text: &'a str,
    pub(super) cursor: usize,
    pub(super) all_tasks: bool,
    pub(super) archived_notes: bool,
    pub(super) closed_tasks: bool,
    pub(super) goto: Option<GotoScope>,
    pub(super) open_first: bool,
    pub(super) links_only: bool,
    pub(super) next_missing_field: bool,
    pub(super) record_field: Option<&'a str>,
    pub(super) source_note: Option<&'a str>,
    pub(super) task_links: bool,
    pub(super) draft_candidates: bool,
    pub(super) draft_splices_allowed: bool,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn build_result(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
    all_tasks: bool,
    closed_tasks: bool,
) -> Result<CaptureCompleteResult, CompleteError> {
    build_result_for(&CompleteRequest {
        bob_dir,
        raw_text,
        cursor,
        all_tasks,
        archived_notes: false,
        closed_tasks,
        goto: None,
        open_first: false,
        links_only: false,
        next_missing_field: false,
        record_field: None,
        source_note: None,
        task_links: false,
        draft_candidates: false,
        draft_splices_allowed: true,
    })
}

pub(super) fn build_result_for(
    request: &CompleteRequest<'_>,
) -> Result<CaptureCompleteResult, CompleteError> {
    // Hold request caches for this completion only. `#` and `=#`
    // catalogs load more than once per keystroke; the scope shares
    // those loads, and drop clears so a later resolve on this thread
    // cannot reuse them.
    let _request_scope = capture::request_context::RequestScope::enter();
    // `--goto` TEXT is a search query, never a draft: answer before any
    // grammar, template, or record rule can read it.
    if let Some(scope) = request.goto {
        return Ok(goto_result(request, scope));
    }
    if capture_language::sase_block::cursor_in_sase_block(
        request.raw_text,
        request.cursor,
    ) {
        // Recipe bytes are opaque; only the machine slot completes.
        let machines = (!request.links_only)
            .then(|| super::machines::try_complete(request))
            .flatten();
        return Ok(machines
            .unwrap_or_else(|| CaptureCompleteResult::empty(request.cursor)));
    }
    if request.links_only {
        let mut result = links_only_result(request)?;
        result.initial_selection = initial_selection(request.raw_text, &result);
        return Ok(result);
    }
    let cursor_field =
        capture_language::completion_field_at(request.raw_text, request.cursor);
    let directive_owns_cursor = cursor_field
        .as_ref()
        .is_some_and(|field| field.context == CompletionContext::Directive);
    // `%z` times and `%o` tags are directive value menus: like the bare
    // `%` menu, they own the caret ahead of the template gate.
    let value_menu_owns_cursor = cursor_field.as_ref().is_some_and(|field| {
        matches!(
            field.context,
            CompletionContext::Snooze | CompletionContext::TaskTag
        )
    });
    if !directive_owns_cursor
        && !value_menu_owns_cursor
        && let Some(mut result) = template_completion_gate(request)?
    {
        result.initial_selection = initial_selection(request.raw_text, &result);
        return Ok(result);
    }
    if request.next_missing_field {
        let mut result = super::records::next_missing_field(request)?;
        result.initial_selection = initial_selection(request.raw_text, &result);
        return Ok(result);
    }
    if request.record_field.is_some() {
        let mut result = super::records::named_field(request)?;
        result.initial_selection = initial_selection(request.raw_text, &result);
        return Ok(result);
    }
    let mut result = build_result_inner(request)?;
    result.initial_selection = initial_selection(request.raw_text, &result);
    Ok(result)
}

/// The Go To rows for an explicit `--goto` search: `task_goto` or
/// `note_goto` for the plain query `TEXT[..cursor]`. This is the only way
/// to reach either context; no draft text opens Go To. Every range covers
/// the whole TEXT, because TEXT is only the query.
fn goto_result(
    request: &CompleteRequest<'_>,
    scope: GotoScope,
) -> CaptureCompleteResult {
    let query = request.raw_text.get(..request.cursor).unwrap_or_default();
    let whole = Replacement {
        start: 0,
        end: request.raw_text.len(),
    };
    let (context, kind, candidates, warnings, note_goto) = match scope {
        GotoScope::Tasks => {
            let (candidates, warnings) = task_goto_candidates(
                request.bob_dir,
                query,
                request.closed_tasks,
            );
            (
                CompletionContext::TaskGoto,
                PickerKind::TaskGoto,
                candidates,
                warnings,
                None,
            )
        }
        GotoScope::Notes => {
            let (candidates, warnings, meta) = note_goto_candidates(
                request.bob_dir,
                query,
                request.archived_notes,
            );
            (
                CompletionContext::NoteGoto,
                PickerKind::NoteGoto,
                candidates,
                warnings,
                Some(meta),
            )
        }
    };
    CaptureCompleteResult {
        replacement: whole,
        context: Some(context),
        candidates,
        warnings,
        picker: Some(PickerDescriptor {
            kind,
            scope: PickerScope::Vault,
            scope_token: scope.token().to_string(),
            note_target: None,
            marker_range: whole,
            trigger_removal_range: whole,
            destination: None,
            continuation: None,
            action_continuation_keys: None,
            action_continuation_aliases: None,
            relationship: None,
        }),
        note_goto,
        ..CaptureCompleteResult::empty(request.cursor)
    }
}

/// Plain-prose completion for `--links-only`: only wikilink note,
/// heading, and block fields complete, plus `((` task links with
/// `--task-links`. Capture grammar never applies, so routes, markers,
/// records, and Work Log phrases stay literal, and the Work Log
/// block-link suppression does not apply.
fn links_only_result(
    request: &CompleteRequest<'_>,
) -> Result<CaptureCompleteResult, CompleteError> {
    let has_source = request.source_note.is_some_and(|note| !note.is_empty());
    let current_note = request.source_note.unwrap_or("");
    if let Some(field) = capture_links::completion_field_at(
        request.raw_text,
        request.cursor,
        current_note.to_string(),
    ) {
        // Same-note `[[#...]]` / `[[#^...]]` fields need an explicit
        // `--source-note`; without one they stay an empty success.
        if field.is_same_note_scope() && !has_source {
            return Ok(CaptureCompleteResult::empty(request.cursor));
        }
        return wikilink_field_result(request.bob_dir, request.cursor, &field);
    }
    // `[[` fields win; a `((` field completes only on request. Without a
    // source note there is no "this note" group.
    if request.task_links
        && let Some(field) = capture_task_wikilinks::prose_completion_field_at(
            request.raw_text,
            request.cursor,
        )
    {
        return Ok(wikilink_task_result(
            request.bob_dir,
            request.cursor,
            field,
            current_note,
            request.open_first,
            request.closed_tasks,
        ));
    }
    Ok(CaptureCompleteResult::empty(request.cursor))
}

/// The `wikilink_task` response for a `((query` field, shared by capture
/// drafts and `--links-only --task-links` prose. Rows group against
/// `owner_note` (vault-relative, with `.md`; empty for no owner).
fn wikilink_task_result(
    bob_dir: &Path,
    cursor: usize,
    field: capture_task_wikilinks::WikilinkTaskField,
    owner_note: &str,
    open_first: bool,
    closed_tasks: bool,
) -> CaptureCompleteResult {
    let (rows, warnings, omitted_closed_tasks) =
        capture_task_wikilinks::candidates(
            bob_dir,
            &field,
            owner_note,
            open_first,
            closed_tasks,
        );
    wikilink_task_response(
        cursor,
        field,
        Candidates::WikilinkTask(rows),
        warnings,
        omitted_closed_tasks,
    )
}

/// The `wikilink_task` response with this draft's own new tasks ahead of the
/// vault's. One discovery answers for both. A leading `^` asks for the
/// draft's tasks alone.
fn draft_wikilink_task_result(
    request: &CompleteRequest<'_>,
    field: capture_task_wikilinks::WikilinkTaskField,
    owner_note: &str,
    options: &capture_language::EditorParseOptions<'_>,
) -> CaptureCompleteResult {
    let bob_dir = request.bob_dir;
    // Record completion has had its turn, so `options` carries no record
    // policy. Without one a record would read as an ordinary task here.
    let record_policy =
        capture_record::record_policy_for_draft(bob_dir, request.raw_text);
    let options = capture_language::EditorParseOptions {
        record_policy: Some(&record_policy),
        ..*options
    };
    let discovered = capture_dependency_tasks::discover_for_search(bob_dir);
    let draft = PickerDraft::parse(request.raw_text, request.cursor, &options);
    let scope =
        LinkScope::new(bob_dir, request.raw_text, &discovered, draft.as_ref());
    let picked = capture_language::CompletionField {
        context: CompletionContext::WikilinkTask,
        route: None,
        block_id: None,
        query: field.query.clone(),
        replacement: field.replacement,
        bare_name: false,
    };
    let draft_rows = draft.as_ref().map_or_else(Vec::new, |draft| {
        super::draft_candidates::link_rows(
            draft,
            &super::draft_candidates::DraftRequest {
                bob_dir,
                raw_text: request.raw_text,
                cursor: request.cursor,
                field: &picked,
                options: &options,
                used_block_ids: Some(&discovered.used_block_ids),
                allow_splices: request.draft_splices_allowed,
            },
            &scope,
            request.open_first,
        )
    });
    let candidates = if field.query.starts_with('^') {
        super::draft_candidates::only_draft(draft_rows)
    } else {
        let vault_rows = capture_task_wikilinks::candidates_with_discovered(
            bob_dir,
            &discovered,
            scope.notes(),
            &field,
            owner_note,
            request.open_first,
            false,
        );
        super::draft_candidates::prepend(
            Candidates::WikilinkTask(vault_rows),
            draft_rows,
        )
    };
    let omitted = request
        .open_first
        .then(|| capture_task_wikilinks::omitted_closed_tasks(&discovered));
    drop(scope);
    wikilink_task_response(
        request.cursor,
        field,
        candidates,
        discovered.warnings,
        omitted,
    )
}

fn wikilink_task_response(
    cursor: usize,
    field: capture_task_wikilinks::WikilinkTaskField,
    candidates: Candidates,
    warnings: Vec<String>,
    omitted_closed_tasks: Option<usize>,
) -> CaptureCompleteResult {
    let marker_range = Replacement {
        start: field.replacement.0,
        end: field.replacement.1,
    };
    CaptureCompleteResult {
        ok: true,
        schema_version: SCHEMA_VERSION,
        grammar: capture_language::GRAMMAR_REVISION,
        cursor,
        replacement: marker_range,
        auto_apply: None,
        context: Some(CompletionContext::WikilinkTask),
        initial_selection: None,
        subject: None,
        candidates,
        target: None,
        theme_suggestion: None,
        r#override: None,
        block_id: None,
        warnings,
        query: Some(field.query),
        owner: None,
        relation: None,
        relation_cancel: None,
        relation_complete: None,
        relation_close_after: None,
        relation_merge: None,
        relation_successor: None,
        picker: Some(PickerDescriptor {
            kind: PickerKind::WikilinkTask,
            scope: PickerScope::Vault,
            scope_token: "((".to_string(),
            note_target: None,
            marker_range,
            trigger_removal_range: Replacement {
                start: field.replacement.0 + 1,
                end: field.replacement.1,
            },
            destination: None,
            continuation: None,
            action_continuation_keys: None,
            action_continuation_aliases: None,
            relationship: None,
        }),
        note_goto: None,
        hidden_count: None,
        omitted_closed_tasks,
        one_off: None,
        project_task_move: None,
        record: None,
        diagnostics: Vec::new(),
        place_menu: None,
        route_scope: None,
    }
}

fn wikilink_field_result(
    bob_dir: &Path,
    cursor: usize,
    field: &capture_links::LinkCompletionField,
) -> Result<CaptureCompleteResult, CompleteError> {
    let index =
        capture_links::NoteIndex::read(bob_dir).map_err(CompleteError::io)?;
    let candidates = match field.context {
        CompletionContext::WikilinkNote => Candidates::WikilinkNote(
            capture_links::note_candidates(field, &index),
        ),
        CompletionContext::WikilinkHeading => Candidates::WikilinkHeading(
            capture_links::heading_candidates(field, &index),
        ),
        CompletionContext::WikilinkBlock => Candidates::WikilinkBlock(
            capture_links::block_candidates(field, &index),
        ),
        CompletionContext::Route
        | CompletionContext::Section
        | CompletionContext::PomodoroBlockId
        | CompletionContext::TaskBlockId
        | CompletionContext::ProjectTaskBlockId
        | CompletionContext::ProjectTaskMove
        | CompletionContext::PomodoroName
        | CompletionContext::PomodoroStartName
        | CompletionContext::PomodoroPastName
        | CompletionContext::PomodoroPastSegment
        | CompletionContext::Task
        | CompletionContext::Drawer
        | CompletionContext::ActiveTask
        | CompletionContext::TaskLink
        | CompletionContext::TaskGoto
        | CompletionContext::NoteGoto
        | CompletionContext::TaskParent
        | CompletionContext::TaskDependency
        | CompletionContext::BlockedTask
        | CompletionContext::RelationTo
        | CompletionContext::RelationFrom
        | CompletionContext::RelationLabel
        | CompletionContext::TaskComplete
        | CompletionContext::TaskType
        | CompletionContext::Directive
        | CompletionContext::Snooze
        | CompletionContext::TaskTag
        | CompletionContext::SaseMachine
        | CompletionContext::PomodoroSplitBase
        | CompletionContext::PomodoroSplitType
        | CompletionContext::PomodoroMergeSrc
        | CompletionContext::PomodoroMergeDest
        | CompletionContext::WorkLog
        | CompletionContext::NotebookSectionBullet
        | CompletionContext::RecordSection
        | CompletionContext::WikilinkTask
        | CompletionContext::RecordTarget
        | CompletionContext::RecordRef
        | CompletionContext::RecordTag
        | CompletionContext::RecordField
        | CompletionContext::RecordValue => {
            unreachable!("link field context")
        }
    };

    Ok(CaptureCompleteResult {
        ok: true,
        schema_version: SCHEMA_VERSION,
        grammar: capture_language::GRAMMAR_REVISION,
        cursor,
        replacement: Replacement {
            start: field.replacement.0,
            end: field.replacement.1,
        },
        auto_apply: None,
        context: Some(field.context),
        initial_selection: None,
        subject: None,
        candidates,
        target: None,
        theme_suggestion: None,
        r#override: None,
        block_id: None,
        warnings: index.warnings(),
        query: None,
        owner: None,
        relation: None,
        relation_cancel: None,
        relation_complete: None,
        relation_close_after: None,
        relation_merge: None,
        relation_successor: None,
        picker: None,
        note_goto: None,
        hidden_count: None,
        omitted_closed_tasks: None,
        one_off: None,
        project_task_move: None,
        record: None,
        diagnostics: Vec::new(),
        place_menu: None,
        route_scope: None,
    })
}

/// Whether a scoped picker (`&`, `~`, `~~`, `((`) lists this capture's own
/// tasks. `-C` asks for closed history and a draft task is always open, so it
/// drops the rows `-D` adds. In the relationship pickers a typed `^` query
/// names the draft and keeps them; `((^` narrows only what `-D` lists.
fn lists_draft_rows(
    request: &CompleteRequest<'_>,
    explicit_draft_query: bool,
) -> bool {
    explicit_draft_query || (request.draft_candidates && !request.closed_tasks)
}

fn build_result_inner(
    request: &CompleteRequest<'_>,
) -> Result<CaptureCompleteResult, CompleteError> {
    let bob_dir = request.bob_dir;
    let raw_text = request.raw_text;
    let cursor = request.cursor;
    let all_tasks = request.all_tasks;
    let closed_tasks = request.closed_tasks;
    if let Some(result) = super::question_answer::try_complete(request) {
        return Ok(result);
    }
    if let Some(result) = super::records::try_complete(request)? {
        return Ok(result);
    }
    let notebook_policy =
        crate::native::capture_notebooks::notebook_policy_for_draft(
            bob_dir, raw_text,
        );
    let highlights_config = crate::native::config::load_highlights_config(
        &crate::native::config::config_path(),
    )
    .ok();
    let (route_scope_config, task_tags) =
        crate::native::config::load_route_scopes_and_task_tags(
            &crate::native::config::config_path(),
        );
    let agents_config = crate::native::config::load_agents_block(
        &crate::native::config::config_path(),
    )
    .ok();
    let machines = agents_config.as_ref().map(|agents| &agents.machines);
    let url_routing = highlights_config
        .as_ref()
        .map(crate::native::url_routing::UrlRoutingPolicy::from_highlights);
    let editor_options = capture_language::EditorParseOptions {
        url_routing: url_routing.as_ref(),
        has_global_destination: false,
        record_policy: None,
        question_policy: None,
        notebook_policy: Some(&notebook_policy),
        known_drawer_keys: None,
        global_route: None,
        priority_level_count:
            crate::native::config::loaded_priority_level_count(),
        route_scopes: Some(&route_scope_config.scopes),
        task_tags: Some(&task_tags.catalog),
        machines,
        sase_blocks: true,
    };
    let current_route = capture_language::editor_item_at_with(
        raw_text,
        cursor,
        &editor_options,
    )
    .and_then(|item| item.route);
    let current_note_path = current_route
        .as_deref()
        .map(capture::route_label)
        .unwrap_or_else(|| capture::route_label(capture::inbox_route()));
    if let Some(field) = capture_links::draft_completion_field_at(
        raw_text,
        cursor,
        current_note_path.clone(),
    ) {
        // In Work Log text, block-link candidates are suppressed because
        // entries reject block links; note and heading completion keeps
        // working. Plain-prose (`--links-only`) callers never capture, so
        // the suppression does not apply there.
        if matches!(field.context, CompletionContext::WikilinkBlock)
            && cursor_in_close_log_text(raw_text, cursor)
        {
            return Ok(CaptureCompleteResult::empty(cursor));
        }
        return wikilink_field_result(bob_dir, cursor, &field);
    }

    // A valid edge `#` owns the caret even when it sits inside a
    // `((query` Task Wikilink; `((` itself still completes at its own
    // positions.
    let type_owns_cursor =
        capture_language::task_type_completion_at(raw_text, cursor).is_some();
    if !type_owns_cursor
        && let Some(field) = capture_task_wikilinks::completion_field_at(
            raw_text,
            cursor,
            &current_note_path,
        )
    {
        if lists_draft_rows(request, false) {
            return Ok(draft_wikilink_task_result(
                request,
                field,
                &current_note_path,
                &editor_options,
            ));
        }
        return Ok(wikilink_task_result(
            bob_dir,
            cursor,
            field,
            &current_note_path,
            request.open_first,
            request.closed_tasks,
        ));
    }

    let marker_field = capture_language::completion_field_at_with(
        raw_text,
        cursor,
        Some(&notebook_policy),
    );
    let skip_work_log = marker_field.as_ref().is_some_and(|field| {
        matches!(
            field.context,
            CompletionContext::Directive
                | CompletionContext::Snooze
                | CompletionContext::TaskTag
        )
    });
    let work_log_field = if skip_work_log {
        None
    } else {
        capture_language::work_log_completion_field_at(raw_text, cursor)
    };
    let mut cached_work_log: Option<(Vec<WorkLogCandidate>, Vec<String>)> =
        None;
    let field = match work_log_field {
        Some(work_log) => {
            let whole = raw_text
                .get(work_log.replacement.0..work_log.replacement.1)
                .unwrap_or("");
            let (rows, warnings) =
                work_log_candidates(bob_dir, &work_log.query, whole)?;
            if rows.is_empty() {
                match marker_field {
                    Some(fallback) => fallback,
                    None => {
                        return Ok(CaptureCompleteResult::empty(cursor));
                    }
                }
            } else {
                cached_work_log = Some((rows, warnings));
                work_log
            }
        }
        None => match marker_field {
            Some(fallback) => fallback,
            None => {
                return Ok(CaptureCompleteResult::empty(cursor));
            }
        },
    };
    if field.context == CompletionContext::RecordTarget {
        // `> @name/…` where `name` is no album: an album's records were
        // listed above.
        return Ok(CaptureCompleteResult::empty(cursor));
    }
    let transfer_role =
        capture_language::transfer_completion_role(raw_text, cursor);
    let names_transfer_note = matches!(
        &transfer_role,
        Some(
            capture_language::TransferCompletionRole::DestinationRoute
                | capture_language::TransferCompletionRole::DestinationNote { .. }
        )
    );
    let merge_in_role =
        capture_language::merge_in_completion_role(raw_text, cursor);
    let include_missing_task_rows = all_tasks
        || (field.context == CompletionContext::Task
            && (merge_in_role.is_some()
                || matches!(
                    &transfer_role,
                    Some(
                        capture_language::TransferCompletionRole::Source { .. }
                    )
                )));

    if field.context == CompletionContext::ProjectTaskMove {
        // A move bullet takes nothing after its ID. The field is read past
        // directives, types, and recipes; the detail is not, so a bullet
        // with one of them has no move to offer.
        let Some(detail) = capture_language::project_task_move_detail(
            raw_text,
            cursor,
            field.replacement,
        ) else {
            return Ok(CaptureCompleteResult::empty(cursor));
        };
        let built = super::candidates::project_task_move_candidates(
            bob_dir,
            &detail,
            &field.query,
        );
        let marker_range = Replacement {
            start: detail.marker_range.0,
            end: detail.marker_range.1,
        };
        let initial_selection =
            (!built.rows.iter().any(|row| row.disabled_reason.is_none()))
                .then_some("none");
        // A lone `- ^` with an empty query offers `^` as a continuation
        // key so a second `^` leaves `- ^^`. The key is not offered for
        // `- :`, for a non-empty query, or outside a sealed project-note
        // item (the detail only exists there). At `- ^^` there is no
        // `project_task_move` context at all. The `.` alias is offered
        // alongside `^` so an empty-filter `.` also leaves `- ^^`.
        let action_continuation_keys = (detail.sigil == '^'
            && field.query.is_empty())
        .then(|| vec!["^".to_string()]);
        let action_continuation_aliases = action_continuation_keys
            .as_ref()
            .map(|_| BTreeMap::from([(".".to_string(), "^".to_string())]));
        return Ok(CaptureCompleteResult {
            ok: true,
            schema_version: SCHEMA_VERSION,
            grammar: capture_language::GRAMMAR_REVISION,
            cursor,
            replacement: Replacement {
                start: field.replacement.0,
                end: field.replacement.1,
            },
            auto_apply: None,
            context: Some(field.context),
            initial_selection,
            subject: None,
            candidates: Candidates::ProjectTaskMove(built.rows),
            target: None,
            theme_suggestion: None,
            r#override: None,
            block_id: None,
            warnings: built.warnings,
            query: Some(field.query),
            owner: None,
            relation: None,
            relation_cancel: None,
            relation_complete: None,
            relation_close_after: None,
            relation_merge: None,
            relation_successor: None,
            one_off: None,
            picker: Some(PickerDescriptor {
                kind: PickerKind::ProjectTaskMove,
                scope: PickerScope::Note,
                scope_token: detail.sigil.to_string(),
                note_target: detail.parent.clone(),
                marker_range,
                trigger_removal_range: marker_range,
                destination: detail.destination.clone(),
                continuation: Some(detail.continuation),
                action_continuation_keys,
                action_continuation_aliases,
                relationship: None,
            }),
            note_goto: None,
            project_task_move: Some(built.context),
            hidden_count: None,
            omitted_closed_tasks: None,
            record: None,
            diagnostics: Vec::new(),
            place_menu: None,
            route_scope: None,
        });
    }

    if matches!(
        field.context,
        CompletionContext::PomodoroBlockId
            | CompletionContext::TaskBlockId
            | CompletionContext::ProjectTaskBlockId
    ) {
        let route = field.route.as_deref().expect("route resolved");
        // A `^` that ends a nested row names that row; every other token is
        // about a task. Record notes only show here, since the field itself
        // was read without a record policy.
        let row = (field.context == CompletionContext::ProjectTaskBlockId)
            .then(|| {
                let record_policy =
                    capture_record::record_policy_for_draft(bob_dir, raw_text);
                capture_language::row_id_prompt(
                    raw_text,
                    cursor,
                    Some(&notebook_policy),
                    Some(&record_policy),
                )
            })
            .flatten();
        let block_field = if let Some(row) = row {
            capture_block_ids::build_row_block_id_field(bob_dir, row)
        } else if field.context == CompletionContext::ProjectTaskBlockId
            && capture_language::project_task_block_id_detail(
                raw_text,
                cursor,
                field.replacement,
            )
            .is_none()
        {
            return Ok(CaptureCompleteResult::empty(cursor));
        } else {
            capture_block_ids::build_block_id_field_with_notebooks(
                bob_dir,
                raw_text,
                cursor,
                &capture_block_ids::BlockIdRequest {
                    route,
                    replacement: field.replacement,
                    context: field.context,
                },
                Some(&notebook_policy),
            )
        };
        let (candidates, mut warnings) = match block_field.intent {
            capture_block_ids::BlockIdIntent::Link => {
                if matches!(field.context, CompletionContext::PomodoroBlockId) {
                    link_candidates(bob_dir, route, &field.query)?
                } else {
                    (Candidates::Task(Vec::new()), Vec::new())
                }
            }
            capture_block_ids::BlockIdIntent::New
            | capture_block_ids::BlockIdIntent::ProjectNote => {
                (Candidates::Task(Vec::new()), Vec::new())
            }
        };
        // Surface bounded ledger warnings for link candidates.
        if matches!(block_field.intent, capture_block_ids::BlockIdIntent::Link)
            && matches!(field.context, CompletionContext::PomodoroBlockId)
        {
            let day_file = pomodoro::day_file_for(bob_dir);
            let mut ledger_warnings = Vec::new();
            let _ = capture_active_tasks::read_ledger(
                &day_file,
                &mut ledger_warnings,
            );
            for warning in ledger_warnings {
                if !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
        }
        return Ok(CaptureCompleteResult {
            ok: true,
            schema_version: SCHEMA_VERSION,
            grammar: capture_language::GRAMMAR_REVISION,
            cursor,
            replacement: Replacement {
                start: field.replacement.0,
                end: field.replacement.1,
            },
            auto_apply: None,
            context: Some(field.context),
            initial_selection: None,
            subject: None,
            candidates,
            target: None,
            theme_suggestion: None,
            r#override: None,
            block_id: Some(block_field),
            warnings,
            query: None,
            owner: None,
            relation: None,
            relation_cancel: None,
            relation_complete: None,
            relation_close_after: None,
            relation_merge: None,
            relation_successor: None,
            picker: None,
            note_goto: None,
            hidden_count: None,
            omitted_closed_tasks: None,
            one_off: None,
            project_task_move: None,
            record: None,
            diagnostics: Vec::new(),
            place_menu: None,
            route_scope: None,
        });
    }

    // A relationship belongs to the task on the cursor's own line, which in
    // a new project is one bullet and not the whole item.
    let picker_draft = is_relationship(field.context)
        .then(|| PickerDraft::parse(raw_text, cursor, &editor_options))
        .flatten();
    let editor_item = match &picker_draft {
        Some(draft) => Some(draft.owner_item()),
        None => capture_language::editor_item_at_with(
            raw_text,
            cursor,
            &editor_options,
        ),
    };
    let route_scope = (field.context == CompletionContext::Route)
        .then(|| {
            editor_item.as_ref().and_then(|item| {
                super::candidates::route_scope_at(
                    item,
                    cursor,
                    &route_scope_config.scopes,
                )
            })
        })
        .flatten();
    // A drawer field at a first-level bullet start carries its own target
    // and accept continuation; the glued `@route+id#` field has neither.
    let bullet = (field.context == CompletionContext::Drawer)
        .then(|| {
            capture_language::drawer_bullet_completion_at(raw_text, cursor)
        })
        .flatten();
    let mut hidden_count = None;
    let mut omitted_closed_tasks = None;
    let mut relation_cancel = None;
    let mut relation_complete = None;
    let mut relation_close_after = None;
    let mut relation_merge = None;
    let mut relation_successor = None;
    let mut subject = None;
    // A `||` probe is the `relation_label` context with `one_off`: the
    // scan behind the field already classified the separator, so this
    // never re-lexes the draft.
    let one_off = field.context == CompletionContext::RelationLabel
        && capture_language::relation_label_token_at(
            raw_text,
            field.replacement.0,
        )
        .is_some_and(|(_, _, hidden)| hidden);
    let mut theme_suggestion = None;
    let mut auto_configured_types = None;
    let mut auto_today_names = Vec::new();
    let mut scope_domain = None;
    let draft_rows = |used_block_ids| {
        picker_draft.as_ref().map_or_else(Vec::new, |draft| {
            super::draft_candidates::rows(
                draft,
                &super::draft_candidates::DraftRequest {
                    bob_dir,
                    raw_text,
                    cursor,
                    field: &field,
                    options: &editor_options,
                    used_block_ids,
                    allow_splices: request.draft_candidates
                        && request.draft_splices_allowed,
                },
            )
        })
    };
    let (mut candidates, mut warnings) = match field.context {
        CompletionContext::Route => {
            let reference_item = editor_item.as_ref().is_some_and(|item| {
                super::directives::is_reference_item(
                    item,
                    raw_text,
                    &field,
                    editor_options.url_routing,
                )
            });
            let candidates = if let Some(scope) = route_scope.as_ref() {
                let menu = scoped_route_candidates(
                    bob_dir,
                    scope.kind,
                    scoped_route_query(&field.query, &scope.key),
                )?;
                scope_domain = Some(menu.domain);
                menu.candidates
            } else {
                route_candidates(bob_dir, &field.query, reference_item)?
            };
            (candidates, Vec::new())
        }
        CompletionContext::Section => {
            let route = field.route.as_deref().expect("route resolved");
            super::candidates::section_candidates_with_raw(
                bob_dir,
                route,
                &field.query,
                Some(raw_text),
                Some(field.replacement),
                Some(&notebook_policy),
                Some(field.replacement.0),
            )?
        }
        CompletionContext::NotebookSectionBullet => {
            let route = field.route.as_deref().expect("route resolved");
            (
                super::candidates::notebook_bullet_candidates(
                    &notebook_policy,
                    raw_text,
                    route,
                    &field.query,
                    field.replacement,
                ),
                Vec::new(),
            )
        }
        CompletionContext::PomodoroBlockId
        | CompletionContext::TaskBlockId
        | CompletionContext::ProjectTaskBlockId => {
            unreachable!("block-id handled above")
        }
        CompletionContext::Task => {
            let route = field.route.as_deref().expect("route resolved");
            // Notebook note bullets only for note-scoped `@nb+` with an
            // explicit `@` route that resolves to a notebook. Bare `+`,
            // task links, dependencies, relations, and task search stay
            // on the task-only scanners.
            if is_explicit_note_scoped_plus(raw_text, &field)
                && is_notebook_route(bob_dir, route)
            {
                (
                    super::candidates::notebook_note_candidates(
                        bob_dir,
                        route,
                        &field.query,
                    )?,
                    Vec::new(),
                )
            } else {
                (
                    task_candidates(
                        bob_dir,
                        route,
                        &field.query,
                        include_missing_task_rows,
                        TaskSearch::MultiField,
                    )?,
                    Vec::new(),
                )
            }
        }
        CompletionContext::Drawer => {
            let quoted = raw_text[field.replacement.0..]
                .strip_prefix('#')
                .is_some_and(|name| name.starts_with(['"', '“']));
            if let Some(bullet) = bullet.as_ref() {
                super::drawers::bullet_drawer_candidates(
                    bob_dir,
                    &bullet.target,
                    &field.query,
                    quoted,
                )?
            } else {
                let route = field.route.as_deref().expect("route resolved");
                super::drawers::drawer_candidates(
                    bob_dir,
                    route,
                    field.block_id.as_deref(),
                    &field.query,
                    quoted,
                )?
            }
        }
        CompletionContext::PomodoroName => {
            let (candidates, warnings, suggestion) =
                super::pomodoros::pomodoro_name_candidates_for_task(
                    bob_dir,
                    &field.query,
                    raw_text[field.replacement.0..].starts_with(['"', '“']),
                    field.route.as_deref().expect("route resolved"),
                    field.block_id.as_deref(),
                    editor_item
                        .as_ref()
                        .is_some_and(|item| !item.body.trim().is_empty()),
                )?;
            theme_suggestion = Some(suggestion);
            (candidates, warnings)
        }
        CompletionContext::PomodoroStartName => {
            let data = super::pomodoros::pomodoro_candidates_for_auto_apply(
                bob_dir,
                &field.query,
                true,
                raw_text[field.replacement.0..].starts_with(['"', '“']),
                false,
            )?;
            auto_configured_types = data.configured_types;
            auto_today_names = data.today_names;
            (data.candidates, data.warnings)
        }
        CompletionContext::PomodoroPastName => {
            let data = super::pomodoros::pomodoro_candidates_for_auto_apply(
                bob_dir,
                &field.query,
                true,
                raw_text[field.replacement.0..].starts_with(['"', '“']),
                true,
            )?;
            auto_configured_types = data.configured_types;
            auto_today_names = data.today_names;
            (data.candidates, data.warnings)
        }
        CompletionContext::PomodoroPastSegment => {
            super::pomodoros::pomodoro_past_segment_candidates(
                bob_dir,
                &field.query,
                capture_language::past_segment_takes_no_time(
                    raw_text,
                    field.replacement.0,
                ),
            )?
        }
        CompletionContext::WorkLog => {
            if let Some((rows, warnings)) = cached_work_log.take() {
                (Candidates::WorkLog(rows), warnings)
            } else {
                let whole = raw_text
                    .get(field.replacement.0..field.replacement.1)
                    .unwrap_or("");
                let (rows, warnings) =
                    work_log_candidates(bob_dir, &field.query, whole)?;
                if rows.is_empty() {
                    return Ok(CaptureCompleteResult::empty(cursor));
                }
                (Candidates::WorkLog(rows), warnings)
            }
        }
        CompletionContext::ActiveTask => {
            active_task_candidates(bob_dir, &field.query)
        }
        CompletionContext::TaskLink => {
            task_link_candidates(bob_dir, &field.query)
        }
        CompletionContext::TaskGoto | CompletionContext::NoteGoto => {
            unreachable!("only `--goto` serves Go To rows")
        }
        CompletionContext::TaskParent => {
            task_parent_candidates(bob_dir, &field.query)
        }
        CompletionContext::ProjectTaskMove => {
            unreachable!("project task move handled above")
        }
        CompletionContext::TaskComplete => {
            // The unfiltered snapshot comes back when the cursor sits
            // at `replacement.start`: the field reports an empty query
            // there, exactly like the `:` picker.
            task_complete_candidates(bob_dir, &field.query, raw_text, cursor)
        }
        CompletionContext::TaskType => {
            let context = super::task_types::build(
                bob_dir,
                raw_text,
                &field,
                editor_item.as_ref(),
            )?;
            subject = Some(context.subject);
            theme_suggestion = Some(context.suggestion);
            auto_configured_types = context.configured_types;
            (Candidates::TaskType(context.candidates), context.warnings)
        }
        CompletionContext::Directive => (
            Candidates::Directive(super::directives::candidates(
                bob_dir,
                raw_text,
                cursor,
                &field,
                editor_item.as_ref(),
            )?),
            // `capture.tags` warnings ride the menus that show tags: the
            // Stage-1 `%` menu (its Tag row) and the `%o` family.
            if field.query.is_empty() || field.query.starts_with(['o', 'O']) {
                task_tags.warnings.clone()
            } else {
                Vec::new()
            },
        ),
        CompletionContext::Snooze => (
            Candidates::Snooze(super::snooze::candidates(
                bob_dir,
                raw_text,
                &field,
                editor_item.as_ref(),
            )?),
            Vec::new(),
        ),
        CompletionContext::TaskTag => (
            Candidates::TaskTag(super::directives::task_tag_rows(
                bob_dir,
                raw_text,
                &field,
                editor_item.as_ref(),
                editor_options.task_tag_catalog(),
            )),
            // The TAGS menu lists the catalog, so it carries the
            // `capture.tags` warnings too.
            task_tags.warnings.clone(),
        ),
        CompletionContext::TaskDependency => {
            // Vault-wide prerequisite scan: the lexical owner of the
            // modifier under the cursor plus every complete `&note:id`
            // already typed in its item feed the already-added guards,
            // so picked rows and typed rows agree.
            let typed: Vec<(String, String)> = editor_item
                .as_ref()
                .map(|found| {
                    found
                        .dependencies
                        .iter()
                        .map(|entry| {
                            (entry.note.clone(), entry.block_id.clone())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let explicit_draft_query =
                super::draft_candidates::is_explicit_draft_query(&field);
            if lists_draft_rows(request, explicit_draft_query) {
                let discovered = (!explicit_draft_query).then(|| {
                    capture_dependency_tasks::discover_for_search(bob_dir)
                });
                let draft_rows = draft_rows(
                    discovered.as_ref().map(|found| &found.used_block_ids),
                );
                if let Some(discovered) = discovered.as_ref() {
                    let (vault_candidates, warnings, omitted) =
                        super::candidates::dependency_candidates_with_discovered(
                            bob_dir,
                            discovered,
                            &field.query,
                            editor_item
                                .as_ref()
                                .and_then(|found| found.dependency_target.as_ref()),
                            &typed,
                            request.open_first,
                            closed_tasks,
                        );
                    omitted_closed_tasks = omitted;
                    (
                        super::draft_candidates::prepend(
                            vault_candidates,
                            draft_rows,
                        ),
                        warnings,
                    )
                } else {
                    (
                        super::draft_candidates::only_draft(draft_rows),
                        Vec::new(),
                    )
                }
            } else {
                let (candidates, warnings, omitted) = dependency_candidates(
                    bob_dir,
                    &field.query,
                    editor_item
                        .as_ref()
                        .and_then(|found| found.dependency_target.as_ref()),
                    &typed,
                    request.open_first,
                    closed_tasks,
                );
                omitted_closed_tasks = omitted;
                (candidates, warnings)
            }
        }
        CompletionContext::BlockedTask => {
            let typed_dependencies: Vec<(String, String)> = editor_item
                .as_ref()
                .map(|found| {
                    found
                        .dependencies
                        .iter()
                        .map(|entry| {
                            (entry.note.clone(), entry.block_id.clone())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let typed_blocked: Vec<(String, String)> = editor_item
                .as_ref()
                .map(|found| {
                    found
                        .blocked_tasks
                        .iter()
                        .map(|entry| {
                            (entry.note.clone(), entry.block_id.clone())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let owner_note = editor_item
                .as_ref()
                .and_then(|found| found.route.as_deref())
                .or_else(|| {
                    editor_item
                        .as_ref()
                        .and_then(|found| found.dependency_target.as_ref())
                        .and_then(|target| target.route.as_deref())
                })
                .unwrap_or_else(|| capture::inbox_route());
            let residence = picker_draft.as_ref().map_or_else(
                || capture::route_label(owner_note),
                |draft| residence(&draft.targets, owner_note),
            );
            let explicit_draft_query =
                super::draft_candidates::is_explicit_draft_query(&field);
            if request.draft_candidates || explicit_draft_query {
                let discovered = (!explicit_draft_query).then(|| {
                    capture_dependency_tasks::discover_open_only_for_search(
                        bob_dir,
                    )
                });
                let draft_rows = draft_rows(
                    discovered.as_ref().map(|found| &found.used_block_ids),
                );
                if let Some(discovered) = discovered.as_ref() {
                    let (vault_candidates, warnings) =
                        super::candidates::blocked_task_candidates_with_discovered(
                            bob_dir,
                            discovered,
                            &field.query,
                            editor_item
                                .as_ref()
                                .and_then(|found| found.dependency_target.as_ref()),
                            owner_note,
                            &residence,
                            &typed_dependencies,
                            &typed_blocked,
                        );
                    (
                        super::draft_candidates::prepend(
                            vault_candidates,
                            draft_rows,
                        ),
                        warnings,
                    )
                } else {
                    (
                        super::draft_candidates::only_draft(draft_rows),
                        Vec::new(),
                    )
                }
            } else {
                blocked_task_candidates(
                    bob_dir,
                    &field.query,
                    editor_item
                        .as_ref()
                        .and_then(|found| found.dependency_target.as_ref()),
                    owner_note,
                    &residence,
                    &typed_dependencies,
                    &typed_blocked,
                )
            }
        }
        CompletionContext::RelationTo | CompletionContext::RelationFrom => {
            let item = editor_item.as_ref();
            let owner_note = item
                .and_then(|found| found.route.as_deref())
                .or_else(|| {
                    item.and_then(|found| found.dependency_target.as_ref())
                        .and_then(|target| target.route.as_deref())
                })
                .unwrap_or_else(|| capture::inbox_route());
            let direction = if field.context == CompletionContext::RelationTo {
                RelationDirection::To
            } else {
                RelationDirection::From
            };
            let explicit_draft_query =
                super::draft_candidates::is_explicit_draft_query(&field);
            if lists_draft_rows(request, explicit_draft_query) {
                let discovered = (!explicit_draft_query).then(|| {
                    capture_dependency_tasks::discover_for_search(bob_dir)
                });
                let draft_rows = draft_rows(
                    discovered.as_ref().map(|found| &found.used_block_ids),
                );
                if let Some(discovered) = discovered.as_ref() {
                    let (vault_candidates, warnings, omitted) =
                        super::candidates::relation_candidates_with_discovered(
                            bob_dir,
                            discovered,
                            &field.query,
                            direction,
                            item.and_then(|found| {
                                found.dependency_target.as_ref()
                            }),
                            &capture::route_label(owner_note),
                            item.map(|found| found.relations.as_slice())
                                .unwrap_or(&[]),
                            item.map(|found| found.dependencies.as_slice())
                                .unwrap_or(&[]),
                            item.map(|found| found.blocked_tasks.as_slice())
                                .unwrap_or(&[]),
                            request.open_first,
                            closed_tasks,
                        );
                    omitted_closed_tasks = omitted;
                    (
                        super::draft_candidates::prepend(
                            vault_candidates,
                            draft_rows,
                        ),
                        warnings,
                    )
                } else {
                    (
                        super::draft_candidates::only_draft(draft_rows),
                        Vec::new(),
                    )
                }
            } else {
                let (candidates, warnings, omitted) = relation_candidates(
                    bob_dir,
                    &field.query,
                    direction,
                    item.and_then(|found| found.dependency_target.as_ref()),
                    &capture::route_label(owner_note),
                    item.map(|found| found.relations.as_slice()).unwrap_or(&[]),
                    item.map(|found| found.dependencies.as_slice())
                        .unwrap_or(&[]),
                    item.map(|found| found.blocked_tasks.as_slice())
                        .unwrap_or(&[]),
                    request.open_first,
                    closed_tasks,
                );
                omitted_closed_tasks = omitted;
                (candidates, warnings)
            }
        }
        CompletionContext::RelationLabel => {
            let policy = super::cancel::load_policy();
            let (mut candidates, warnings, count) = relation_label_suggestions(
                bob_dir,
                &field.query,
                one_off,
                &policy,
            );
            hidden_count = Some(count);
            if let Candidates::RelationLabel(rows) = &candidates
                && rows.iter().any(|row| row.closes_after)
            {
                relation_close_after = super::close_after::preview(
                    bob_dir,
                    raw_text,
                    field.replacement.0,
                    editor_item.as_ref(),
                    &policy,
                );
            }
            if !policy.cancel_labels.is_empty()
                && let Some(plan) = super::cancel::plan_relation_cancel(
                    bob_dir,
                    raw_text,
                    field.replacement.0,
                    editor_item.as_ref(),
                    &field.query,
                    &policy,
                )
            {
                if let Candidates::RelationLabel(rows) = &mut candidates
                    && let Some(reason) = plan.row_disable.as_deref()
                {
                    disable_label_rows(rows, reason, |key| {
                        policy.is_cancel_label(key)
                    });
                }
                relation_cancel = Some(plan.response);
            }
            if !policy.complete_labels.is_empty()
                && let Some(plan) = super::complete::plan_relation_complete(
                    bob_dir,
                    raw_text,
                    field.replacement.0,
                    editor_item.as_ref(),
                    &field.query,
                    &policy,
                )
            {
                if let Candidates::RelationLabel(rows) = &mut candidates
                    && let Some(reason) = plan.row_disable.as_deref()
                {
                    disable_label_rows(rows, reason, |key| {
                        policy.is_complete_label(key)
                    });
                }
                relation_complete = Some(plan.response);
            }
            if !policy.merge_labels.is_empty()
                && let Some(plan) = super::merge::plan_relation_merge(
                    bob_dir,
                    raw_text,
                    field.replacement.0,
                    editor_item.as_ref(),
                    &field.query,
                    &policy,
                )
            {
                if let Candidates::RelationLabel(rows) = &mut candidates
                    && let Some(reason) = plan.row_disable.as_deref()
                {
                    disable_label_rows(rows, reason, |key| {
                        policy.is_merge_label(key)
                    });
                }
                relation_merge = Some(plan.response);
            }
            if !(policy.successor_labels.is_empty()
                && policy.agent_wait_labels.is_empty())
                && let Some(plan) = super::successor::plan_relation_successor(
                    bob_dir,
                    raw_text,
                    field.replacement.0,
                    editor_item.as_ref(),
                    &field.query,
                    &policy,
                )
            {
                relation_successor = Some(plan);
            }
            (candidates, warnings)
        }
        CompletionContext::PomodoroSplitBase => {
            let (candidates, warnings) =
                super::pomodoros::pomodoro_split_base_candidates(
                    bob_dir,
                    &field.query,
                )?;
            (candidates, warnings)
        }
        CompletionContext::PomodoroSplitType => {
            let (candidates, warnings) =
                super::pomodoros::pomodoro_split_type_candidates(
                    bob_dir,
                    raw_text,
                    cursor,
                    &field.query,
                )?;
            (candidates, warnings)
        }
        CompletionContext::PomodoroMergeSrc => {
            let (candidates, warnings) =
                super::pomodoros::pomodoro_merge_src_candidates(
                    bob_dir,
                    &field.query,
                )?;
            (candidates, warnings)
        }
        CompletionContext::PomodoroMergeDest => {
            let (candidates, warnings) =
                super::pomodoros::pomodoro_merge_dest_candidates(
                    bob_dir,
                    raw_text,
                    cursor,
                    &field.query,
                )?;
            (candidates, warnings)
        }
        CompletionContext::WikilinkNote
        | CompletionContext::WikilinkHeading
        | CompletionContext::WikilinkBlock
        | CompletionContext::WikilinkTask
        | CompletionContext::SaseMachine
        | CompletionContext::RecordTarget
        | CompletionContext::RecordRef
        | CompletionContext::RecordTag
        | CompletionContext::RecordSection
        | CompletionContext::RecordField
        | CompletionContext::RecordValue => {
            unreachable!("marker field context")
        }
    };

    if let Some(reason) = picker_draft
        .as_ref()
        .and_then(|draft| draft.refusal(field.context, bob_dir))
    {
        super::draft_candidates::disable_all(&mut candidates, reason);
    }

    // Transfer-assist scoping: a `>` line reuses the ordinary contexts,
    // so narrow them here — movable-or-mergeable sources, minus-source
    // merge targets, and the sections a merge can name — and say on each
    // destination row what choosing it does.
    let mix_record_create = transfer_role.is_none() && merge_in_role.is_none();
    if let Some(role) = transfer_role {
        super::transfer_assist::apply(
            request,
            &field,
            role,
            &mut candidates,
            &mut warnings,
        )?;
    }
    if let Some(role) = merge_in_role {
        super::transfer_assist::apply_merge_in(
            bob_dir,
            &field,
            role,
            editor_item.as_ref().map(|item| (raw_text, item)),
            &mut candidates,
        )?;
    }

    let mut replacement = Replacement {
        start: field.replacement.0,
        end: field.replacement.1,
    };
    if field.context == CompletionContext::Route {
        if route_scope.is_some() {
            super::candidates::annotate_scoped_route_continuations(
                &mut candidates,
                replacement.start,
            );
        } else {
            let item_leading = editor_item.as_ref().is_some_and(|item| {
                let after_replacement =
                    raw_text.as_bytes().get(field.replacement.1);
                field.replacement.0 == item.start + 1
                    && (field.replacement.1 == raw_text.len()
                        || after_replacement.is_some_and(|byte| {
                            *byte == b'\n' || byte.is_ascii_whitespace()
                        }))
            });
            // Both a lone `@album/` and one after a `>` open the record menu
            // instead of starting a new record.
            super::candidates::annotate_record_route_continuations(
                &mut candidates,
                replacement.start,
                item_leading || names_transfer_note,
            );
        }
    }
    if field.context == CompletionContext::Section
        && mix_record_create
        && let Some(expanded) = super::candidates::mix_record_section_create(
            bob_dir,
            raw_text,
            &field,
            &mut candidates,
        )
    {
        replacement = expanded;
    }
    // Notebook `#section^id`: the section replacement owns only the
    // section selector; a glued `^id` suffix stays outside the range so
    // accepting a row retains it.
    if field.context == CompletionContext::Section
        && replacement.start == field.replacement.0
        && replacement.end == field.replacement.1
        && let Some(trimmed) =
            trim_notebook_section_suffix(bob_dir, raw_text, &field, &candidates)
    {
        replacement = trimmed;
    }

    // Resolve the notebook target once so empty section menus still carry
    // their notebook chrome and typed query. The row-kind check remains a
    // fallback for notebook section candidates produced without a target.
    let notebook_target = (field.context == CompletionContext::Section
        || field.context == CompletionContext::NotebookSectionBullet)
        .then(|| {
            super::candidates::notebook_menu_target(
                &notebook_policy,
                field.route.as_deref().unwrap_or_default(),
                field.replacement.0,
            )
        })
        .flatten();

    // Bob owns the search query for task pickers and relation completion.
    // Relation target queries are decoded here so clients never parse a
    // quoted note component; relation target and label contexts carry
    // their lexical owner.
    let (query, owner) = if matches!(
        field.context,
        CompletionContext::TaskDependency
            | CompletionContext::BlockedTask
            | CompletionContext::Task
            | CompletionContext::TaskParent
            | CompletionContext::TaskComplete
            | CompletionContext::TaskType
            | CompletionContext::Directive
            | CompletionContext::Snooze
            | CompletionContext::TaskTag
            | CompletionContext::Drawer
            | CompletionContext::NotebookSectionBullet
            | CompletionContext::RelationTo
            | CompletionContext::RelationFrom
            | CompletionContext::RelationLabel
            | CompletionContext::WorkLog
    ) {
        (
            Some(field.query.clone()),
            if matches!(
                field.context,
                CompletionContext::TaskDependency
                    | CompletionContext::BlockedTask
                    | CompletionContext::RelationTo
                    | CompletionContext::RelationFrom
                    | CompletionContext::RelationLabel
            ) {
                editor_item
                    .as_ref()
                    .and_then(|item| item.dependency_target.clone())
                    .map(|target| {
                        completion_owner(bob_dir, editor_item.as_ref(), target)
                    })
            } else {
                None
            },
        )
    } else {
        (None, None)
    };
    // Notebook section menus carry the typed query (empty for an
    // unfiltered list) so selection can tell an empty filter, which
    // opens with nothing selected, from a typed one. Every other
    // `section` menu keeps its query-free shape.
    let query = match field.context {
        CompletionContext::NotebookSectionBullet
        | CompletionContext::WorkLog => Some(field.query.clone()),
        CompletionContext::Section
            if notebook_target.is_some()
                || is_notebook_section_menu(&candidates) =>
        {
            Some(field.query.clone())
        }
        _ => query,
    };
    let query = match route_scope.as_ref() {
        Some(scope) => {
            Some(scoped_route_query(&field.query, &scope.key).to_string())
        }
        None => query,
    };
    // The relation token behind a label field: its direction plus the
    // sigil-to-`|` range, derived from the same scan that produced the
    // field, never by re-lexing bytes here.
    let relation = if field.context == CompletionContext::RelationLabel {
        capture_language::relation_label_token_at(raw_text, field.replacement.0)
            .map(|(start, direction, _)| CompletionRelation {
                direction,
                range: Replacement {
                    start,
                    end: field.replacement.0,
                },
            })
    } else {
        None
    };
    let mut picker = picker_descriptor(raw_text, &field);
    if matches!(
        field.context,
        CompletionContext::TaskParent | CompletionContext::Task
    ) && let (Some(picker), Some(item)) =
        (picker.as_mut(), editor_item.as_ref())
    {
        picker.relationship =
            apply_relationship_picker(bob_dir, &mut candidates, item);
    }
    // A named-start name field carries override context when exactly one
    // session runs and no earlier session operator is in the draft.
    let override_info = (field.context == CompletionContext::PomodoroStartName)
        .then(|| capture_language::pomodoro_start_override_at(raw_text, cursor))
        .flatten()
        .and_then(|keeps_ledger| {
            running_pomodoro_session(bob_dir).map(|running| {
                OverrideCompletion {
                    keeps_ledger,
                    running,
                }
            })
        });
    if field.bare_name {
        let replaced = raw_text
            .get(field.replacement.0..field.replacement.1)
            .unwrap_or("");
        apply_bare_start_name_replacements(&mut candidates, replaced);
    }
    if bullet.as_ref().is_some_and(|bullet| bullet.continuation) {
        super::drawers::append_continuation(&mut candidates);
    }
    if field.context == CompletionContext::Drawer {
        super::drawers::place_cursor_after(
            &mut candidates,
            field.replacement.0,
        );
    }
    // A section bullet's continuation appends the nested `  - ` line to
    // every row and records `cursor_after` past it; without a
    // continuation the rows still carry `cursor_after` past their
    // replacement so clients can place the caret.
    if field.context == CompletionContext::NotebookSectionBullet {
        let continuation =
            capture_language::notebook_section_bullet_completion_at(
                raw_text,
                cursor,
                &notebook_policy,
            )
            .is_some_and(|bullet| bullet.continuation);
        super::candidates::append_section_continuation(
            &mut candidates,
            continuation,
            replacement.start,
        );
    }

    let auto_apply = match (route_scope.as_ref(), scope_domain.as_deref()) {
        (Some(scope), Some(domain)) => super::auto_apply::decorate_route_scope(
            &mut candidates,
            &super::auto_apply::RouteScopeExpansion {
                bob_dir,
                key: &scope.key,
                kind: scope.kind,
                domain,
                expand_unique: route_scope_config.expand_unique,
            },
            field.context,
            raw_text,
            cursor,
            &field,
            editor_item.as_ref(),
            &editor_options,
        ),
        _ if field.context == CompletionContext::TaskTag => {
            super::auto_apply::decorate_task_tag(
                &mut candidates,
                editor_options.task_tag_catalog(),
                raw_text,
                cursor,
                &field,
                editor_item.as_ref(),
                &editor_options,
                agents_config
                    .as_ref()
                    .and_then(super::machines::MachineMenu::new)
                    .as_ref(),
            )
        }
        _ => super::auto_apply::decorate(
            &mut candidates,
            auto_configured_types.as_deref(),
            &auto_today_names,
            field.context,
            raw_text,
            cursor,
            &field,
            editor_item.as_ref(),
            &editor_options,
        ),
    };

    let drawer_target = if field.context == CompletionContext::Drawer {
        bullet
            .as_ref()
            .and_then(|bullet| {
                super::drawers::fresh_bullet_target(&bullet.target)
            })
            .or_else(|| drawer_completion_target(bob_dir, &field, &candidates))
    } else {
        None
    };
    let place_menu =
        place_menu_for(&field, drawer_target.as_ref(), notebook_target);
    Ok(CaptureCompleteResult {
        ok: true,
        schema_version: SCHEMA_VERSION,
        grammar: capture_language::GRAMMAR_REVISION,
        cursor,
        replacement,
        auto_apply,
        context: Some(field.context),
        initial_selection: None,
        subject,
        candidates,
        target: drawer_target,
        theme_suggestion,
        r#override: override_info,
        block_id: None,
        warnings,
        query,
        owner,
        relation,
        relation_cancel,
        relation_complete,
        relation_close_after,
        relation_merge,
        relation_successor,
        picker,
        note_goto: None,
        hidden_count,
        omitted_closed_tasks,
        one_off: one_off.then_some(true),
        project_task_move: None,
        record: None,
        diagnostics: Vec::new(),
        place_menu,
        route_scope,
    })
}

/// Preselect for a typed notebook section menu (`create_row_return =
/// preselect_clean`): any enabled non-create row keeps the default first
/// row, a lone create row is selected unless it is a near miss, and
/// refused-only or empty menus open with nothing selected.
fn notebook_menu_initial_selection(
    candidates: &Candidates,
) -> Option<&'static str> {
    let Candidates::Section(rows) = candidates else {
        return None;
    };
    let has_enabled_section = rows.iter().any(|row| {
        matches!(
            row,
            super::model::SectionMenuRow::Section(section)
                if section.refused.is_none()
        )
    });
    if has_enabled_section {
        return None;
    }
    let create = rows.iter().find_map(|row| match row {
        super::model::SectionMenuRow::NotebookCreate(create) => Some(create),
        _ => None,
    });
    match create {
        None => Some("none"),
        Some(row)
            if row
                .detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with("did you mean")) =>
        {
            Some("none")
        }
        Some(_) => None,
    }
}

/// True for a `section` response backed by a notebook menu: any row
/// carries the `notebook_section` kind or a section-create row. Plain
/// record, area, and project section menus stay chrome-free.
fn is_notebook_section_menu(candidates: &Candidates) -> bool {
    if let Candidates::Section(rows) = candidates {
        rows.iter().any(|row| match row {
            super::model::SectionMenuRow::Section(section) => {
                section.kind == Some("notebook_section")
            }
            super::model::SectionMenuRow::NotebookCreate(_) => true,
            super::model::SectionMenuRow::Create(_) => false,
        })
    } else {
        false
    }
}

/// Bob-authored place-menu chrome for the `drawer`, notebook `section`,
/// and `notebook_section_bullet` contexts. Drawer chrome reproduces
/// today's Mac copy so older apps can keep their fallback when it is
/// absent.
fn place_menu_for(
    field: &capture_language::CompletionField,
    drawer_target: Option<&super::model::DrawerTarget>,
    notebook_target: Option<super::candidates::NotebookMenuTarget>,
) -> Option<super::model::PlaceMenu> {
    use super::model::{PlaceMenu, PlaceMenuGroup};
    const FOOTER: &str = "⏎ choose · ⎋ close";
    if field.context == CompletionContext::Drawer {
        let caption = drawer_target
            .map(|target| {
                let id = target
                    .block_id
                    .as_deref()
                    .map(|id| format!("^{id} "))
                    .unwrap_or_default();
                format!("{id}{} ({})", target.text, target.route)
            })
            .unwrap_or_default();
        return Some(PlaceMenu {
            kind: "drawer",
            title: "Drawer".to_string(),
            caption,
            groups: vec![
                PlaceMenuGroup {
                    id: "task".to_string(),
                    title: "On this task".to_string(),
                },
                PlaceMenuGroup {
                    id: "recent".to_string(),
                    title: "Recent".to_string(),
                },
                PlaceMenuGroup {
                    id: "new".to_string(),
                    title: String::new(),
                },
            ],
            new_row_prefix: "＋ ".to_string(),
            empty_hint: None,
            results_label: "drawers".to_string(),
            footer_hint: FOOTER.to_string(),
        });
    }
    let target = notebook_target?;
    if field.context == CompletionContext::NotebookSectionBullet
        || field.context == CompletionContext::Section
    {
        let caption = match (&target.owner, target.is_new) {
            (Some(owner), false) => {
                format!("📓 {} · {owner}", target.title)
            }
            (None, false) => format!("📓 {}", target.title),
            (Some(owner), true) => {
                format!("📓 New notebook · {} · {owner}", target.title)
            }
            (None, true) => {
                format!("📓 New notebook · {}", target.title)
            }
        };
        return Some(PlaceMenu {
            kind: "notebook_section",
            title: "Section".to_string(),
            caption,
            groups: vec![
                PlaceMenuGroup {
                    id: "notebook".to_string(),
                    title: "In this notebook".to_string(),
                },
                PlaceMenuGroup {
                    id: "draft".to_string(),
                    title: "Earlier in this draft".to_string(),
                },
                PlaceMenuGroup {
                    id: "new".to_string(),
                    title: String::new(),
                },
            ],
            new_row_prefix: "＋ ".to_string(),
            empty_hint: Some("Type a section name".to_string()),
            results_label: "sections".to_string(),
            footer_hint: FOOTER.to_string(),
        });
    }
    None
}

/// Template completion uses a same-length masked draft so template syntax and
/// row values never become picker queries.
/// True for an explicit `@route+` token (note-scoped plus) as opposed
/// to a bare `+` picker. The whitespace-delimited token holding the
/// replacement must start with `@`.
fn is_explicit_note_scoped_plus(
    raw_text: &str,
    field: &capture_language::CompletionField,
) -> bool {
    let tokens = capture_language::tokenize_with_spans(raw_text);
    tokens.into_iter().any(|token| {
        token.start <= field.replacement.0
            && field.replacement.1 <= token.end
            && token.text.starts_with('@')
            && token.text.contains('+')
    })
}

fn is_notebook_route(bob_dir: &Path, route: &str) -> bool {
    let target = bob_dir.join(capture::route_label(route));
    std::fs::read_to_string(&target).is_ok_and(|contents| {
        if let Some(frontmatter) =
            crate::native::projects::parse_frontmatter(&contents)
        {
            return crate::native::projects::frontmatter_is_notebook(
                &frontmatter,
            );
        }
        contents.contains("[[notebook]]")
    })
}

fn trim_notebook_section_suffix(
    bob_dir: &Path,
    raw_text: &str,
    field: &capture_language::CompletionField,
    candidates: &Candidates,
) -> Option<Replacement> {
    let Candidates::Section(rows) = candidates else {
        return None;
    };
    // Detect a notebook target: the section menu contains a notebook
    // create row, or the route file is a notebook.
    let is_notebook_menu = rows.iter().any(|row| {
        matches!(row, super::model::SectionMenuRow::NotebookCreate(_))
    }) || {
        let route = field.route.as_deref()?;
        let contents =
            std::fs::read_to_string(bob_dir.join(capture::route_label(route)))
                .ok()?;
        super::candidates::is_notebook_route_contents(&contents)
    };
    if !is_notebook_menu {
        return None;
    }
    let token = raw_text.get(field.replacement.0..field.replacement.1)?;
    let caret = token.find('^')?;
    Some(Replacement {
        start: field.replacement.0,
        end: field.replacement.0 + caret,
    })
}

fn template_completion_gate(
    request: &CompleteRequest<'_>,
) -> Result<Option<CaptureCompleteResult>, CompleteError> {
    let raw_text = request.raw_text;
    let cursor = request.cursor;
    let analysis = crate::native::capture_language::template::analyze(raw_text);
    if analysis.directive.is_none() {
        return Ok(None);
    }

    let (directive_range, _) =
        analysis.directive.as_ref().expect("checked directive");
    if (directive_range.start..=directive_range.end).contains(&cursor)
        || crate::native::capture_language::template::cursor_on_template_row(
            &analysis, cursor,
        )
        || analysis.placeholders.iter().any(|placeholder| {
            placeholder.range.start <= cursor && cursor <= placeholder.range.end
        })
    {
        return Ok(Some(CaptureCompleteResult::empty(cursor)));
    }

    let masked = crate::native::capture_language::template::masked(raw_text);
    let masked_request = CompleteRequest {
        raw_text: &masked,
        draft_splices_allowed: false,
        ..*request
    };
    let mut result = build_result_inner(&masked_request)?;
    // Template drafts never carry type leads: the mask above blanks the
    // `%t` directive range, so the lead probe inside `task_types::build`
    // cannot see it and would read the directive line as a plain new task.
    // Strip here, where the unmasked analysis still proves template-ness.
    if let Candidates::TaskType(rows) = &mut result.candidates {
        for row in rows.iter_mut() {
            row.lead = None;
        }
    }
    if matches!(
        result.context,
        Some(
            CompletionContext::PomodoroBlockId
                | CompletionContext::TaskBlockId
                | CompletionContext::ProjectTaskBlockId
        )
    ) || analysis.placeholders.iter().any(|placeholder| {
        result.replacement.start < placeholder.range.end
            && placeholder.range.start < result.replacement.end
    }) {
        return Ok(Some(CaptureCompleteResult::empty(cursor)));
    }
    Ok(Some(result))
}

fn drawer_completion_target(
    bob_dir: &Path,
    field: &capture_language::CompletionField,
    candidates: &Candidates,
) -> Option<DrawerTarget> {
    let route = field.route.clone()?;
    let route_label = capture::route_label(&route);
    let block_id = field.block_id.clone();
    // Prefer the parent text already resolved for task rows.
    if let Candidates::Drawer(rows) = candidates
        && let Some(first) = rows.first()
    {
        return Some(DrawerTarget {
            route: route_label,
            block_id,
            text: first.text.clone(),
        });
    }
    // Fall back to reading the parent directly so `target` is present
    // even when the drawer list is empty.
    let note_path = bob_dir.join(&route_label);
    let content = std::fs::read_to_string(&note_path).ok()?;
    let settings = crate::native::note_tasks::read_settings(bob_dir);
    let scan = crate::native::note_tasks::scan(&content, &settings);
    let parent =
        block_id
            .as_deref()
            .and_then(|id| match scan.by_block_id(id) {
                crate::native::note_tasks::BlockIdLookup::Found(task) => {
                    Some(task)
                }
                _ => None,
            });
    Some(DrawerTarget {
        route: route_label,
        block_id,
        text: parent
            .map(|task| task.description.clone())
            .unwrap_or_default(),
    })
}

fn initial_selection(
    raw_text: &str,
    result: &CaptureCompleteResult,
) -> Option<&'static str> {
    if matches!(
        result.context,
        Some(CompletionContext::Directive | CompletionContext::Snooze)
    ) {
        return Some("none");
    }
    if matches!(result.context, Some(CompletionContext::TaskTag)) {
        return task_tag_initial_selection(result);
    }
    if matches!(result.context, Some(CompletionContext::WorkLog)) {
        return Some("none");
    }
    if result.route_scope.is_some() && result.candidates.is_empty() {
        return Some("none");
    }
    if matches!(result.context, Some(CompletionContext::ProjectTaskMove)) {
        return match &result.candidates {
            Candidates::ProjectTaskMove(rows)
                if rows.iter().any(|row| row.disabled_reason.is_none()) =>
            {
                None
            }
            Candidates::ProjectTaskMove(_) => Some("none"),
            _ => None,
        };
    }
    if matches!(result.context, Some(CompletionContext::PomodoroMergeSrc))
        && result.replacement.start == result.replacement.end
    {
        return Some("none");
    }
    // An exact record stem at the end of the token is already complete:
    // leave Return available to submit instead of reselecting that row.
    if matches!(result.context, Some(CompletionContext::RecordRef))
        && result.cursor == result.replacement.end
        && result
            .query
            .as_ref()
            .is_some_and(|query| match &result.candidates {
                Candidates::RecordRef(rows) => {
                    rows.iter().any(|row| row.stem.eq_ignore_ascii_case(query))
                }
                _ => false,
            })
    {
        return Some("none");
    }
    // Notebook section menus open unfiltered with nothing selected; a
    // typed query selects the first enabled non-create row, except a
    // lone create row follows the preselect rule below.
    if matches!(
        result.context,
        Some(CompletionContext::NotebookSectionBullet)
    ) || (matches!(result.context, Some(CompletionContext::Section))
        && result
            .place_menu
            .as_ref()
            .is_some_and(|menu| menu.kind == "notebook_section"))
    {
        if result.query.as_deref() == Some("") {
            return Some("none");
        }
        return notebook_menu_initial_selection(&result.candidates);
    }
    if result.query.as_deref() != Some("") {
        return None;
    }
    // An empty drawer query (`@route+id#`) opens with nothing selected,
    // even though the `#` is glued to the ID.
    if matches!(result.context, Some(CompletionContext::Drawer)) {
        return Some("none");
    }
    // A bare `+` on record note text opens the record_ref list with nothing
    // selected, so an accept never submits on the same Return.
    if matches!(result.context, Some(CompletionContext::RecordRef)) {
        return Some("none");
    }
    if matches!(result.context, Some(CompletionContext::RecordTag)) {
        return Some("none");
    }
    let marker =
        raw_text.get(result.replacement.start..result.replacement.end)?;
    let bare = match result.context? {
        CompletionContext::TaskType => marker == "#",
        CompletionContext::Directive => marker == "%",
        _ => false,
    };
    if !bare {
        return None;
    }
    let left_edge = raw_text[..result.replacement.start]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    let right_edge = raw_text[result.replacement.end..]
        .chars()
        .next()
        .is_none_or(char::is_whitespace);
    (left_edge && right_edge).then_some("none")
}

/// The TAGS menu opens with nothing selected for an empty query (like bare
/// `#`, `%`, and `%z`), when the query already names a complete tag at the
/// token end (so Return submits instead of re-accepting it), and when no
/// row is enabled. A complete tag is a row's exact name or a reserved
/// built-in, which parses even when the configured catalog leaves it
/// unlisted. Any other typed query preselects the best row.
fn task_tag_initial_selection(
    result: &CaptureCompleteResult,
) -> Option<&'static str> {
    let Candidates::TaskTag(rows) = &result.candidates else {
        return Some("none");
    };
    let query = result.query.as_deref().unwrap_or_default();
    let exact = result.cursor == result.replacement.end
        && (rows.iter().any(|row| row.name.eq_ignore_ascii_case(query))
            || crate::native::task_tags::is_reserved(query));
    let enabled = rows.iter().any(|row| row.disabled_reason.is_none());
    (query.is_empty() || exact || !enabled).then_some("none")
}

fn work_log_candidates(
    bob_dir: &Path,
    query: &str,
    whole_summary: &str,
) -> Result<(Vec<WorkLogCandidate>, Vec<String>), CompleteError> {
    if query.chars().count() < WORK_LOG_MIN_QUERY_CHARS {
        return Ok((Vec::new(), Vec::new()));
    }
    let catalog = log_history::load(bob_dir, Some(Duration::from_secs(30)))
        .map_err(|error| CompleteError::io(error.to_string()))?;
    let exclude_key = log_history::normalize(whole_summary);
    let candidates =
        log_history::rank_phrases(&catalog, LogKind::Work, Some(query))
            .into_iter()
            .filter(|row| row.phrase.key != exclude_key)
            .take(MAX_WORK_LOG_CANDIDATES)
            .map(|row| WorkLogCandidate {
                replacement: row.phrase.text.clone(),
                text: row.phrase.text.clone(),
                key: row.phrase.key.clone(),
                uses: row.phrase.uses,
                last_used: row.phrase.last_used.clone(),
                recency_rank: row.phrase.recency_rank,
                matched: row.matched,
            })
            .collect();
    Ok((candidates, catalog.warnings.clone()))
}

fn completion_owner(
    bob_dir: &Path,
    item: Option<&capture_language::EditorItemParse>,
    target: DependencyTarget,
) -> CompletionOwner {
    let mut enriched = CompletionOwner {
        target,
        text: None,
        note_path: None,
        status_symbol: None,
        status_name: None,
    };
    match enriched.target.kind {
        DependencyTargetKind::NewTask => {
            if let Some(item) = item.filter(|item| !item.body.trim().is_empty())
            {
                enriched.text = Some(item.body.clone());
            }
        }
        DependencyTargetKind::ExistingTask => {
            let (Some(route), Some(block_id)) = (
                enriched.target.route.as_deref(),
                enriched.target.block_id.as_deref(),
            ) else {
                return enriched;
            };
            let discovered = capture_dependency_tasks::discover(bob_dir);
            let note = capture::route_label(route);
            let Ok(path) = capture_dependency_tasks::resolve_dependency_note(
                bob_dir,
                &discovered,
                &note,
            ) else {
                return enriched;
            };
            let note_path = capture_dependency_tasks::display_path(&path);
            let mut matches = discovered.tasks.iter().filter(|task| {
                task.note_path == note_path
                    && task.block_id.as_deref() == Some(block_id)
            });
            let Some(task) = matches.next() else {
                return enriched;
            };
            if matches.next().is_some() {
                return enriched;
            }
            enriched.text = Some(task.text.clone());
            enriched.note_path = Some(task.note_path.clone());
            enriched.status_symbol = Some(task.status_symbol);
            enriched.status_name = Some(task.status_name.clone());
        }
    }
    enriched
}

fn picker_descriptor(
    raw_text: &str,
    field: &capture_language::CompletionField,
) -> Option<PickerDescriptor> {
    match field.context {
        CompletionContext::TaskParent => {
            let marker_range = Replacement {
                start: field.replacement.0,
                end: field.replacement.1,
            };
            let selector =
                raw_text.get(marker_range.start..marker_range.end)?;
            let action_continuation_keys = if selector == "+"
                && capture_language::editor_item_at(
                    raw_text,
                    field.replacement.1,
                )
                .is_some_and(|item| {
                    item.line_start == item.line_end
                        && raw_text
                            .get(item.start..item.end)
                            .is_some_and(|text| text.trim() == "+")
                }) {
                Some(
                    (0..=9)
                        .map(|digit| digit.to_string())
                        .chain(std::iter::once("+".to_string()))
                        .collect(),
                )
            } else {
                None
            };
            let continuation =
                parent_task_comma_continuation(raw_text, marker_range, "@x+y");
            let action_continuation_aliases =
                action_continuation_keys.as_ref().map(|_| {
                    BTreeMap::from([(String::from(","), String::from("+"))])
                });
            Some(PickerDescriptor {
                kind: PickerKind::ParentTask,
                scope: PickerScope::Vault,
                scope_token: "+".to_string(),
                note_target: None,
                marker_range,
                trigger_removal_range: marker_range,
                destination: None,
                continuation,
                action_continuation_keys,
                action_continuation_aliases,
                relationship: None,
            })
        }
        CompletionContext::ProjectTaskMove => {
            unreachable!("project task move handled above")
        }
        CompletionContext::TaskGoto | CompletionContext::NoteGoto => {
            unreachable!("only `--goto` serves Go To rows")
        }
        CompletionContext::TaskComplete => {
            // The replacement already covers the whole `!` token,
            // sigil included, so both ranges are the token. The
            // continuation keys apply only to a bare whole-item `!`:
            // an editor hands `!!` and `![[` straight back to prose
            // and embeds.
            let marker_range = Replacement {
                start: field.replacement.0,
                end: field.replacement.1,
            };
            let bare = raw_text
                .get(marker_range.start..marker_range.end)
                .is_some_and(|token| token == "!");
            Some(PickerDescriptor {
                kind: PickerKind::TaskComplete,
                scope: PickerScope::Vault,
                scope_token: "!".to_string(),
                note_target: None,
                marker_range,
                trigger_removal_range: marker_range,
                destination: None,
                continuation: None,
                action_continuation_keys: bare
                    .then(|| vec!["!".to_string(), "[".to_string()]),
                action_continuation_aliases: None,
                relationship: None,
            })
        }
        CompletionContext::Task => {
            let route = field.route.as_deref()?;
            let line = capture_language::split_physical_lines(raw_text)
                .into_iter()
                .find(|line| {
                    field.replacement.0 >= line.start
                        && field.replacement.0 <= line.end
                })?;
            let token = capture_language::tokenize_line_with_spans(&line)
                .into_iter()
                .find(|token| {
                    token.start <= field.replacement.0
                        && token.end >= field.replacement.1
                })?;
            let plus = token.text.find('+')?;
            let plus_start = token.start + plus;
            if plus_start >= field.replacement.0 {
                return None;
            }
            let scope_token = format!("@{route}+");
            let marker_range = Replacement {
                start: token.start,
                end: field.replacement.1,
            };
            let continuation = parent_task_comma_continuation(
                raw_text,
                Replacement {
                    start: field.replacement.0,
                    end: field.replacement.1,
                },
                "y",
            );
            Some(PickerDescriptor {
                kind: PickerKind::ParentTask,
                scope: PickerScope::Note,
                scope_token,
                note_target: Some(capture::route_label(route)),
                marker_range,
                trigger_removal_range: Replacement {
                    start: plus_start,
                    end: field.replacement.1,
                },
                destination: None,
                continuation,
                action_continuation_keys: None,
                action_continuation_aliases: None,
                relationship: None,
            })
        }
        _ => None,
    }
}

/// Advertise accept-and-continue only when Bob's comma rewrite lane would
/// extend the row inserted by this picker. The simulation keeps rewrite
/// eligibility as the single source of truth for marker placement,
/// transfer exclusions, and trailing text.
fn parent_task_comma_continuation(
    raw_text: &str,
    replacement: Replacement,
    inserted_member: &str,
) -> Option<String> {
    let mut simulated = raw_text.to_string();
    simulated
        .replace_range(replacement.start..replacement.end, inserted_member);
    let comma_start = replacement.start + inserted_member.len();
    simulated.insert(comma_start, ',');
    let comma_end = comma_start + 1;
    let rewrite = capture_language::rewrite_draft(&simulated, Some(comma_end));
    let edit = rewrite.edits.as_slice();
    (rewrite.rule == Some(capture_language::RewriteRule::ExpandSigilAlias)
        && edit.len() == 1
        && edit[0].start == comma_start
        && edit[0].end == comma_end
        && edit[0].replacement == " +")
        .then(|| " +".to_string())
}
