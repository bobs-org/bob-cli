//! Bob-authored completion rows for capture's `%` directives.

use std::{fs, path::Path};

use chrono::{Days, NaiveDate};

use super::model::{
    CandidateContinuation, CompleteError, DirectiveCandidate, TaskTagCandidate,
};
use crate::native::{
    capture::{
        select_default_pomodoro_line, DefaultPomodoroBranch,
        DefaultPomodoroSelection,
    },
    capture_editor_policies::EditorPolicies,
    capture_language::{
        self, CompletionContext, CompletionField, EditorItemParse, EditorMode,
        SpanKind,
    },
    capture_pomodoros::{self, PomodoroEntry, PomodoroState},
    config, env, pomodoro,
    url_routing::{classify_token, RoutingEntry, UrlRoutingPolicy},
};

/// The `%` menu at `cursor`, the request's real caret: a field can reach past
/// it, and only a caret at the end of the whole token may expand one.
pub(super) fn candidates(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    item: Option<&EditorItemParse>,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let policies = EditorPolicies::load(bob_dir, raw_text);
    let options = policies.options();
    let priority_result =
        config::load_priority_property(&config::config_path());
    let priority_error =
        priority_result.as_ref().err().map(ToString::to_string);
    let priority = priority_result.ok();
    let freshness_result =
        config::load_freshness_config(&config::config_path());
    let freshness_error =
        freshness_result.as_ref().err().map(ToString::to_string);
    let freshness = freshness_result.ok();
    let item_index = item.map_or(0, |item| item.index);
    let resolved_item =
        capture_language::parse_for_editor_with(raw_text, &options)
            .items
            .into_iter()
            .find(|candidate| candidate.index == item_index);
    let line = physical_line(raw_text, field);
    let template = capture_language::template::analyze_for_capture(
        raw_text,
        Some(&policies.record),
    );
    let request = DirectiveRequest {
        bob_dir,
        raw_text,
        field,
        options,
        item_index,
        item: resolved_item.as_ref(),
        line,
        reference_policy: policies.url_routing.as_ref(),
        template: &template,
        priority: priority.as_ref(),
        priority_error: priority_error.as_deref(),
        freshness: freshness.as_ref(),
        freshness_error: freshness_error.as_deref(),
        today: env::current_datetime().date(),
    };

    match field.query.as_bytes().first().map(u8::to_ascii_lowercase) {
        Some(b'f') => fresh_candidates(&request),
        Some(b's') => sase_or_schedule_candidates(&request, cursor),
        Some(b'p') => priority_candidates(&request),
        Some(b'o') => task_tag_candidates(&request),
        _ => Ok(stage_one_candidates(&request, cursor)),
    }
}

/// Reuse directive parsing and capture's target guard for typed `%z` values.
/// The helper is read-only: it resolves the existing task and checks the same
/// event/status restrictions used by the snooze planner.
pub(super) fn snooze_refusal(
    bob_dir: &Path,
    raw_text: &str,
    field: &CompletionField,
    item: Option<&EditorItemParse>,
    token: &str,
    today: NaiveDate,
) -> Option<String> {
    let highlights =
        config::load_highlights_config(&config::config_path()).ok();
    let reference_policy =
        highlights.as_ref().map(UrlRoutingPolicy::from_highlights);
    let record_policy = crate::native::capture_record::record_policy_for_draft(
        bob_dir, raw_text,
    );
    let notebook_policy =
        crate::native::capture_notebooks::notebook_policy_for_draft(
            bob_dir, raw_text,
        );
    let priority = config::load_priority_property(&config::config_path()).ok();
    let (route_scope_config, task_tags) =
        config::load_route_scopes_and_task_tags(&config::config_path());
    let agents_config = config::load_agents_config(&config::config_path()).ok();
    let machines = agents_config.as_ref().map(|agents| &agents.machines);
    let options = capture_language::EditorParseOptions {
        url_routing: reference_policy.as_ref(),
        has_global_destination: false,
        record_policy: Some(&record_policy),
        question_policy: None,
        notebook_policy: Some(&notebook_policy),
        known_drawer_keys: None,
        global_route: None,
        priority_level_count: priority
            .as_ref()
            .map(|property| property.level_count() as u32),
        route_scopes: Some(&route_scope_config.scopes),
        task_tags: Some(&task_tags.catalog),
        machines,
        sase_blocks: true,
    };
    let item_index = item.map_or(0, |item| item.index);
    let resolved_item =
        capture_language::parse_for_editor_with(raw_text, &options)
            .items
            .into_iter()
            .find(|candidate| candidate.index == item_index);
    let template = capture_language::template::analyze_for_capture(
        raw_text,
        Some(&record_policy),
    );
    let request = DirectiveRequest {
        bob_dir,
        raw_text,
        field,
        options,
        item_index,
        item: resolved_item.as_ref(),
        line: physical_line(raw_text, field),
        reference_policy: reference_policy.as_ref(),
        template: &template,
        priority: priority.as_ref(),
        priority_error: None,
        freshness: None,
        freshness_error: None,
        today,
    };
    task_directive_refusal(&request, token)
}

/// The TAGS menu for a `task_tag` field: listed catalog rows with the
/// resolver's disabled reasons. The owning item is parsed once without the
/// token under the cursor (the shape step, exactly as the Stage-1 Tag row
/// asks it), and the token's line is scanned for sibling `%o:` directives.
/// It reads only the config and route policies the directive menu already
/// loads; rows carry no vault data.
pub(super) fn task_tag_rows(
    bob_dir: &Path,
    raw_text: &str,
    field: &CompletionField,
    item: Option<&EditorItemParse>,
    catalog: &crate::native::task_tags::TaskTagCatalog,
) -> Vec<TaskTagCandidate> {
    let highlights =
        config::load_highlights_config(&config::config_path()).ok();
    let reference_policy =
        highlights.as_ref().map(UrlRoutingPolicy::from_highlights);
    let record_policy = crate::native::capture_record::record_policy_for_draft(
        bob_dir, raw_text,
    );
    let notebook_policy =
        crate::native::capture_notebooks::notebook_policy_for_draft(
            bob_dir, raw_text,
        );
    let route_scope_config =
        config::load_route_scopes_config(&config::config_path());
    let agents_config = config::load_agents_config(&config::config_path()).ok();
    let machines = agents_config.as_ref().map(|agents| &agents.machines);
    let options = capture_language::EditorParseOptions {
        url_routing: reference_policy.as_ref(),
        has_global_destination: false,
        record_policy: Some(&record_policy),
        question_policy: None,
        notebook_policy: Some(&notebook_policy),
        known_drawer_keys: None,
        global_route: None,
        priority_level_count: config::loaded_priority_level_count(),
        route_scopes: Some(&route_scope_config.scopes),
        task_tags: Some(catalog),
        machines,
        sase_blocks: true,
    };
    let template = capture_language::template::analyze_for_capture(
        raw_text,
        Some(&record_policy),
    );
    let line = physical_line(raw_text, field);
    let request = DirectiveRequest {
        bob_dir,
        raw_text,
        field,
        options,
        item_index: item.map_or(0, |item| item.index),
        item: None,
        line,
        reference_policy: reference_policy.as_ref(),
        template: &template,
        priority: None,
        priority_error: None,
        freshness: None,
        freshness_error: None,
        today: env::current_datetime().date(),
    };
    let probe_item = candidate_item(&request, "");
    let child_line = line
        .zip(probe_item.as_ref())
        .is_some_and(|(line, item)| line.start > item.start);
    let sibling_names = line
        .map(|line| {
            capture_language::other_task_tag_names_on_line(
                line.text,
                line.start,
                &(field.replacement.0..field.replacement.1),
            )
        })
        .unwrap_or_default();
    let probe = super::task_tags::TagMenuProbe {
        item: probe_item,
        child_line,
        sibling_names,
    };
    super::task_tags::rows(catalog, field, &probe, || {
        let (signature, warnings) =
            crate::native::agent_signature::resolve_agent_for_request();
        crate::native::agent_signature::agent_present(
            signature.as_ref(),
            &warnings,
        )
    })
}

struct DirectiveRequest<'a> {
    bob_dir: &'a Path,
    raw_text: &'a str,
    field: &'a CompletionField,
    options: capture_language::EditorParseOptions<'a>,
    item_index: usize,
    item: Option<&'a EditorItemParse>,
    line: Option<capture_language::RawLine<'a>>,
    reference_policy: Option<&'a UrlRoutingPolicy>,
    template: &'a capture_language::template::TemplateAnalysis,
    priority: Option<&'a config::PriorityProperty>,
    priority_error: Option<&'a str>,
    freshness: Option<&'a config::FreshnessConfig>,
    freshness_error: Option<&'a str>,
    today: NaiveDate,
}

/// Whether a completion belongs to a reference item: one the parse already
/// claimed, or the one-line form it will claim once this field is filled in.
pub(super) fn is_reference_item(
    item: &EditorItemParse,
    raw_text: &str,
    field: &CompletionField,
    policy: Option<&UrlRoutingPolicy>,
) -> bool {
    item.mode == EditorMode::Ref
        || item.spans.iter().any(|span| span.kind == SpanKind::RefUrl)
        || policy.is_some_and(|policy| {
            bare_url_reference(raw_text, field, item, policy)
        })
}

fn stage_one_candidates(
    request: &DirectiveRequest<'_>,
    cursor: usize,
) -> Vec<DirectiveCandidate> {
    let query = request.field.query.to_ascii_lowercase();
    let listening_configured =
        config::load_highlights_config(&config::config_path())
            .ok()
            .and_then(|config| config.listen_command().map(str::to_string))
            .is_some();
    let is_reference = request.item.is_some_and(|item| {
        is_reference_item(
            item,
            request.raw_text,
            request.field,
            request.reference_policy,
        )
    });
    let notebook_create = request.item.and_then(|item| {
        notebook_create_offer(
            request.raw_text,
            request.field,
            item.index,
            &request.options,
        )
    });
    let note_target = pomodoro_note_target(request.bob_dir);
    // Every clip row reads one probe parse of a plain `%c` for its
    // destination and its refusal: neither `!` nor `*` moves a clip.
    let clip = [CLIP_FILE_TOKEN, CLIP_EXPAND_TOKEN]
        .iter()
        .any(|token| token[1..].starts_with(query.as_str()))
        .then(|| clip_row_facts(request));
    let mut rows = Vec::with_capacity(8);

    for token in ["%c", CLIP_FILE_TOKEN, CLIP_EXPAND_TOKEN, "%n", "%t", "%l"] {
        if token == "%l" && !is_reference {
            continue;
        }
        // Bare `%` keeps one Clip row; its modifiers wait for `%c`.
        if matches!(token, CLIP_FILE_TOKEN | CLIP_EXPAND_TOKEN)
            && query.is_empty()
        {
            continue;
        }
        if !query.is_empty() && !token[1..].starts_with(query.as_str()) {
            continue;
        }
        let spec = capture_language::directive_registry()
            .iter()
            .find(|spec| token.starts_with(spec.token))
            .expect("registered item directive");
        let (name, summary, detail) = match token {
            "%n" if notebook_create.is_some() => (
                notebook_create.as_ref().unwrap().name.to_string(),
                notebook_create.as_ref().unwrap().summary.to_string(),
                notebook_create.as_ref().unwrap().detail.clone(),
            ),
            "%n" => (
                spec.name.to_string(),
                spec.summary.to_string(),
                note_target.detail.clone(),
            ),
            "%c" => (
                spec.name.to_string(),
                spec.summary.to_string(),
                clip.as_ref()
                    .map(|clip| clip.detail(CLIP_COUNT_HINTS))
                    .unwrap_or_default(),
            ),
            CLIP_FILE_TOKEN => (
                "As a file".to_string(),
                "Save clipboard text as a linked file".to_string(),
                clip.as_ref()
                    .map(|clip| clip.detail(CLIP_FILE_COUNT_HINTS))
                    .unwrap_or_default(),
            ),
            CLIP_EXPAND_TOKEN => (
                "Expand now".to_string(),
                "Put clipboard content in this draft now".to_string(),
                clip.as_ref()
                    .map(|clip| clip.detail(CLIP_EXPAND_COUNT_HINTS))
                    .unwrap_or_default(),
            ),
            "%t" => (
                spec.name.to_string(),
                spec.summary.to_string(),
                "Put a blank line after the first item, then add one row per capture."
                    .to_string(),
            ),
            "%l" if listening_configured => (
                spec.name.to_string(),
                spec.summary.to_string(),
                "A listen command is configured.".to_string(),
            ),
            "%l" => (
                spec.name.to_string(),
                spec.summary.to_string(),
                "No `highlights.listen_command` is configured.".to_string(),
            ),
            _ => unreachable!(),
        };
        let mut disabled = match token {
            "%c" | CLIP_FILE_TOKEN | CLIP_EXPAND_TOKEN => {
                clip.as_ref().and_then(|clip| clip.disabled.clone())
            }
            // The notebook-create parser intentionally carries its own
            // missing-summary diagnostic while the author is still filling
            // the new note. Keep this `%n` action selectable so the record
            // editor can ask for the required summary next.
            "%n" if notebook_create.is_some() => None,
            "%n" => probe_refusal(request, token)
                .or_else(|| note_target.disabled.clone()),
            "%t" if request.item.is_some_and(|item| item.index > 0) => Some(
                "`%t` marks the first item as the template.".to_string(),
            ),
            "%t" => probe_refusal(request, token),
            "%l" if !listening_configured => Some(
                "Configure `highlights.listen_command` to enable companion audio."
                    .to_string(),
            ),
            "%l" => probe_refusal(request, token),
            _ => None,
        };
        if token == "%n" && has_other_item_directive_on_line(request, "%n") {
            disabled = Some(
                "A Pomodoro note can use only one `%n` directive on this line."
                    .to_string(),
            );
        }
        let mut replacement = if disabled.is_some() {
            String::new()
        } else {
            token.to_string()
        };
        if !replacement.is_empty()
            && leading_marker(request.raw_text, request.field)
            && !request
                .raw_text
                .get(request.field.replacement.1..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(char::is_whitespace)
        {
            replacement.push(' ');
        }
        // The star expands only where it ends at the cursor, so the client
        // stops there, before any separator this row adds.
        let continuation = (token == CLIP_EXPAND_TOKEN && disabled.is_none())
            .then(|| CandidateContinuation {
                cursor: request.field.replacement.0 + token.len(),
                next_missing_field: false,
                rewrite: true,
            });
        rows.push(candidate(
            token,
            name,
            summary,
            Some("item"),
            Some("directive"),
            Some(detail),
            disabled,
            replacement,
            continuation,
            request.field.replacement.0,
        ));
    }

    if query.is_empty()
        && request.template.directive.is_none()
        && candidate_item(request, "")
            .as_ref()
            .is_some_and(is_task_directive_target)
    {
        rows.extend([
            task_stage_one_row(
                request,
                "%f",
                "Fresh",
                "Fresh Next or Ready",
                fresh_stage_one_detail(request),
            ),
            task_stage_one_row(
                request,
                "%s",
                "Schedule",
                "Defer this task",
                schedule_stage_one_detail(request.today),
            ),
            task_stage_one_row(
                request,
                "%z",
                "Snooze",
                "Wake later today",
                "Choose a later time today; relative times resolve from the current clock."
                    .to_string(),
            ),
            task_stage_one_row(
                request,
                "%p",
                "Priority",
                "Set priority and schedule",
                priority_stage_one_detail(request),
            ),
            task_tag_stage_one_row(request),
        ]);
    }
    if query.is_empty()
        && let Some(row) = sase_directive_row(request, cursor)
        && !rows.iter().any(|existing| existing.token == SASE_ROW_TOKEN)
    {
        rows.push(row);
    }
    rows
}

const SASE_ROW_TOKEN: &str = "%sase:";
const SASE_ROW_NAME: &str = "SASE recipe";
const SASE_ROW_SUMMARY: &str = "Save a recipe on this task";
const SASE_ROW_DETAIL: &str =
    "Type %sa to start. Writes the recipe on its own indented line.";
const SASE_ROW_MACHINE_DETAIL: &str =
    "Type %sa to start. Choose a machine, then write the recipe on the new line.";

/// Exact `%sa` / `%sas` / `%sase` offer the empty recipe instead of
/// Schedule, and nothing while the caret is still inside the word. A
/// completed `%sase!` never converts to a set.
fn sase_or_schedule_candidates(
    request: &DirectiveRequest<'_>,
    cursor: usize,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let typed = current_token(request);
    if typed == "%sase!"
        || typed.starts_with("%sase!")
        || typed.starts_with("%sase:")
    {
        return Ok(Vec::new());
    }
    if matches!(typed.as_str(), "%sa" | "%sas" | "%sase") {
        return Ok(sase_directive_row(request, cursor).into_iter().collect());
    }
    schedule_candidates(request)
}

/// Bob-authored empty `%sase:` row when the shared proof accepts this site.
fn sase_directive_row(
    request: &DirectiveRequest<'_>,
    cursor: usize,
) -> Option<DirectiveCandidate> {
    let expansion = capture_language::prove_sase_directive_expansion(
        request.raw_text,
        cursor,
        request.field.replacement,
        &request.options,
    )?;
    Some(candidate(
        SASE_ROW_TOKEN,
        SASE_ROW_NAME.to_string(),
        SASE_ROW_SUMMARY.to_string(),
        Some("task"),
        Some("directive"),
        Some(
            if expansion.opens_machine_menu {
                SASE_ROW_MACHINE_DETAIL
            } else {
                SASE_ROW_DETAIL
            }
            .to_string(),
        ),
        None,
        expansion.replacement,
        // With a choice of machines the caret stops at the colon, and the
        // next request opens the MACHINE menu.
        expansion
            .opens_machine_menu
            .then_some(CandidateContinuation {
                cursor: expansion.cursor_after,
                next_missing_field: false,
                rewrite: false,
            }),
        expansion.cursor_after,
    ))
}

/// The Stage-1 Tag row's kind on the wire.
const TASK_TAG_ROW_KIND: &str = "task_tag";

/// How many listed catalog tags the Tag row's detail previews.
const TAG_ROW_PREVIEW: usize = 3;

/// The Stage-1 Tag row: one Task-group row for the `%o:<tag>` directive.
/// Accepting it inserts `%o:` with no trailing space and the cursor at its
/// end; its `continuation` asks the client to complete again there, which
/// opens the TAGS menu (the `task_tag` context), like the other Task rows
/// chain into their value menus. Its detail previews the first listed
/// catalog tags; its disabled reason is the resolver's shape step.
fn task_tag_stage_one_row(
    request: &DirectiveRequest<'_>,
) -> DirectiveCandidate {
    let spec = tag_spec();
    let disabled = tag_row_refusal(request);
    let replacement = if disabled.is_some() {
        String::new()
    } else {
        capture_language::TASK_TAG_PREFIX.to_string()
    };
    let cursor_after = request.field.replacement.0 + replacement.len();
    let continuation = disabled.is_none().then_some(CandidateContinuation {
        cursor: cursor_after,
        next_missing_field: false,
        rewrite: false,
    });
    candidate(
        spec.token,
        spec.name.to_string(),
        spec.summary.to_string(),
        Some("task"),
        Some(TASK_TAG_ROW_KIND),
        Some(tag_row_detail(request)),
        disabled,
        replacement,
        continuation,
        cursor_after,
    )
}

fn tag_spec() -> &'static capture_language::DirectiveSpec {
    capture_language::directive_registry()
        .iter()
        .find(|spec| spec.token == "%o")
        .expect("registered tag directive")
}

/// "Writes a tag after the task text — #agent, #off, #on, …": the first
/// few listed catalog tags.
fn tag_row_detail(request: &DirectiveRequest<'_>) -> String {
    let listed = request
        .options
        .task_tag_catalog()
        .entries()
        .iter()
        .filter(|entry| entry.listed)
        .collect::<Vec<_>>();
    let mut preview = listed
        .iter()
        .take(TAG_ROW_PREVIEW)
        .map(|entry| entry.tag.as_str())
        .collect::<Vec<_>>();
    if listed.len() > TAG_ROW_PREVIEW {
        preview.push("…");
    }
    if preview.is_empty() {
        return "Writes a tag after the task text".to_string();
    }
    format!("Writes a tag after the task text — {}", preview.join(", "))
}

/// The Tag row's disabled reason: the resolver's shape step, asked of the
/// item without the `%o` token. Only the task's own line takes a tag.
fn tag_row_refusal(request: &DirectiveRequest<'_>) -> Option<String> {
    let token = capture_language::TASK_TAG_PREFIX;
    let Some(item) = candidate_item(request, "") else {
        return Some(
            "Complete the capture item before choosing a task directive."
                .to_string(),
        );
    };
    if let Some(line) = request.line
        && line.start > item.start
    {
        return Some(crate::native::task_tag_policy::child_line_error(token));
    }
    crate::native::task_tag_policy::reject_editor_shape(&item, token, None)
}

/// Directive-stage rows for a typed `%o…` token. `%o`, `%o:`, `%o:<name>`,
/// and `%o;` open the TAGS menu (the `task_tag` context) instead, so this
/// sees them only where that menu does not open (Work Log text): exact
/// `%o` filters to the Tag row, and a complete `%o:` form has no rows. A
/// malformed spelling (`%oagent`, `%o:#agent`, `%off`) shows the Tag row
/// disabled with its teaching.
fn task_tag_candidates(
    request: &DirectiveRequest<'_>,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let typed = current_token(request);
    if typed == "%o" {
        return Ok(vec![task_tag_stage_one_row(request)]);
    }
    let parsed = capture_language::classify_completion_token(&typed);
    if matches!(
        parsed,
        capture_language::DirectiveOccurrence::Complete {
            kind: capture_language::DirectiveKind::TaskTag { .. },
            ..
        }
    ) {
        return Ok(Vec::new());
    }
    let reason = capture_language::malformed_task_tag_teaching(
        &typed,
        request.options.task_tag_catalog(),
    )
    .map(|(message, _)| message)
    .or_else(|| occurrence_error(&parsed))
    .unwrap_or_else(|| format!("`{typed}` is not a tag directive"));
    let spec = tag_spec();
    Ok(vec![disabled_directive(
        request,
        &typed,
        spec.name,
        spec.summary,
        TASK_TAG_ROW_KIND,
        reason,
    )])
}

fn task_stage_one_row(
    request: &DirectiveRequest<'_>,
    token: &str,
    name: &str,
    summary: &str,
    detail: String,
) -> DirectiveCandidate {
    let probe_token = if token == "%z" { "%z1530" } else { token };
    let mut disabled = task_directive_refusal(request, probe_token);
    if token == "%p" {
        disabled =
            disabled.or_else(|| request.priority_error.map(str::to_string));
    }
    let replacement = if disabled.is_some() {
        String::new()
    } else {
        token.to_string()
    };
    let continuation = disabled.is_none().then(|| CandidateContinuation {
        cursor: request.field.replacement.0 + replacement.len(),
        next_missing_field: false,
        rewrite: false,
    });
    let cursor_after = if replacement.is_empty() {
        request.field.replacement.0
    } else {
        request.field.replacement.0 + replacement.len()
    };
    candidate(
        token,
        name.to_string(),
        summary.to_string(),
        Some("task"),
        Some("directive"),
        Some(detail),
        disabled,
        replacement,
        continuation,
        cursor_after,
    )
}

fn candidate(
    token: &str,
    name: String,
    summary: String,
    group: Option<&'static str>,
    kind: Option<&'static str>,
    detail: Option<String>,
    disabled_reason: Option<String>,
    replacement: String,
    continuation: Option<CandidateContinuation>,
    cursor_after: usize,
) -> DirectiveCandidate {
    DirectiveCandidate {
        token: token.to_string(),
        name,
        summary,
        group,
        kind,
        detail,
        disabled_reason,
        replacement,
        cursor_after,
        continuation,
    }
}

fn physical_line<'a>(
    raw_text: &'a str,
    field: &CompletionField,
) -> Option<capture_language::RawLine<'a>> {
    capture_language::split_physical_lines(raw_text)
        .into_iter()
        .find(|line| {
            field.replacement.0 >= line.start && field.replacement.1 <= line.end
        })
}

fn is_task_directive_target(item: &EditorItemParse) -> bool {
    matches!(item.mode, EditorMode::Task | EditorMode::PomodoroTask)
        || selects_existing_task(item)
}

fn creates_new_task(item: &EditorItemParse) -> bool {
    matches!(item.mode, EditorMode::Task)
        || (item.mode == EditorMode::PomodoroTask
            && !item.body.trim().is_empty())
}

fn selects_existing_task(item: &EditorItemParse) -> bool {
    (item.block_id.is_some()
        && matches!(
            item.mode,
            EditorMode::TaskToggle
                | EditorMode::PomodoroLink
                | EditorMode::TaskDependency
        ))
        || item.local_destination_markers.iter().any(|marker| {
            marker.block_id.is_some()
                && matches!(
                    marker.mode,
                    EditorMode::TaskToggle
                        | EditorMode::PomodoroLink
                        | EditorMode::TaskDependency
                )
        })
}

fn fresh_candidates(
    request: &DirectiveRequest<'_>,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let typed = current_token(request);
    let parsed = capture_language::classify_completion_token(&typed);
    let ready_only = matches!(
        parsed,
        capture_language::DirectiveOccurrence::Complete {
            kind: capture_language::DirectiveKind::Fresh { ready: true },
            ..
        }
    );
    if !matches!(
        parsed,
        capture_language::DirectiveOccurrence::Complete {
            kind: capture_language::DirectiveKind::Fresh { .. },
            ..
        }
    ) {
        let reason = occurrence_error(&parsed)
            .unwrap_or_else(|| format!("`{typed}` is not a Fresh directive"));
        return Ok(vec![disabled_directive(
            request,
            &typed,
            "Fresh",
            "Choose Fresh Next or Fresh Ready",
            "fresh",
            reason,
        )]);
    }

    let (next, ready) = fresh_details(request);
    let tokens: &[&str] = if ready_only { &["%f0"] } else { &["%f", "%f0"] };
    Ok(tokens
        .iter()
        .map(|token| {
            let (name, summary, detail) = if *token == "%f0" {
                (
                    "Fresh Ready",
                    "Confirm the new task as Ready",
                    ready.clone(),
                )
            } else {
                ("Fresh Next", "Confirm the new task as Next", next.clone())
            };
            let mut row = stage_two_task_candidate(
                request, token, name, summary, "fresh", detail,
            );
            if request.freshness_error.is_some()
                && row.disabled_reason.is_none()
            {
                row.detail = request.freshness_error.map(|error| {
                    format!("Freshness cadence unavailable: {error}")
                });
            }
            row
        })
        .collect())
}

fn schedule_candidates(
    request: &DirectiveRequest<'_>,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let typed = current_token(request);
    let parsed = capture_language::classify_completion_token(&typed);
    let typed_offset = match parsed {
        capture_language::DirectiveOccurrence::Complete {
            kind: capture_language::DirectiveKind::Schedule { offset },
            ..
        } => Some(offset),
        _ => None,
    };
    if typed_offset.is_none() {
        let reason = occurrence_error(&parsed).unwrap_or_else(|| {
            format!("`{typed}` is not a Schedule directive")
        });
        return Ok(vec![disabled_directive(
            request,
            &typed,
            "Schedule",
            "Choose a day count",
            "schedule",
            reason,
        )]);
    }

    let query = request
        .field
        .query
        .strip_prefix('s')
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut rows = Vec::new();
    if typed != "%s" {
        let offset = typed_offset.expect("valid schedule token");
        if let Some(row) = schedule_row(request, &typed, offset, true) {
            rows.push(row);
        }
    }
    let mut presets = vec![("%s".to_string(), 1_u64)];
    presets.extend(
        [2_u64, 3, 4, 5, 6, 7, 14, 30]
            .into_iter()
            .map(|day| (format!("%s{day}"), day)),
    );
    for (token, offset) in presets {
        if typed_offset == Some(offset) && token != typed {
            continue;
        }
        let value = token.strip_prefix("%s").unwrap_or_default();
        if !query.is_empty() && !value.starts_with(&query) {
            continue;
        }
        if typed == token {
            // The typed default `%s` is already represented by its preset.
            // Other valid typed spellings get a separate echo row above.
            if let Some(row) = schedule_row(request, &token, offset, false) {
                rows.push(row);
            }
            continue;
        }
        if let Some(row) = schedule_row(request, &token, offset, false) {
            rows.push(row);
        }
    }
    Ok(rows)
}

fn schedule_row(
    request: &DirectiveRequest<'_>,
    token: &str,
    offset: u64,
    echo: bool,
) -> Option<DirectiveCandidate> {
    let date =
        crate::native::capture::scheduled_date_string(request.today, offset);
    let (detail, date_label) = match date {
        Ok(date) if offset == 0 => (
            "`%s0` schedules the task for today; it does not defer it."
                .to_string(),
            format!("today · {date}"),
        ),
        Ok(date) => {
            let label = format_weekday_date(&date);
            (
                if echo {
                    format!("Keep this exact token spelling; scheduled for {label}.")
                } else {
                    format!("Scheduled for {label}.")
                },
                label,
            )
        }
        Err(error) => {
            let message = error.message;
            return Some(disabled_directive(
                request,
                token,
                "Schedule",
                "Schedule date is out of range",
                "schedule",
                message,
            ));
        }
    };
    let mut detail = detail;
    if let Some(priority) = same_line_token(request, SpanKind::Priority) {
        detail.push_str(&format!(
            " Priority {priority} is set; this explicit date wins with no roll."
        ));
    }
    let summary = if offset == 0 {
        format!("Schedule today · {date_label}")
    } else {
        format!("Schedule {date_label}")
    };
    Some(stage_two_task_candidate(
        request, token, "Schedule", &summary, "schedule", detail,
    ))
}

fn priority_candidates(
    request: &DirectiveRequest<'_>,
) -> Result<Vec<DirectiveCandidate>, CompleteError> {
    let typed = current_token(request);
    let Some(property) = request.priority else {
        return Ok(vec![disabled_directive(
            request,
            &typed,
            "Priority",
            "Priority configuration unavailable",
            "priority",
            request
                .priority_error
                .unwrap_or("Priority levels are not configured.")
                .to_string(),
        )]);
    };
    let parsed = capture_language::classify_completion_token(&typed);
    let typed_level = match parsed {
        capture_language::DirectiveOccurrence::Complete {
            kind: capture_language::DirectiveKind::Priority { level },
            ..
        } => Some(level),
        _ => None,
    };
    if typed_level.is_none() {
        let reason = occurrence_error(&parsed).unwrap_or_else(|| {
            format!("`{typed}` is not a Priority directive")
        });
        return Ok(vec![disabled_directive(
            request,
            &typed,
            "Priority",
            "Choose a configured level",
            "priority",
            reason,
        )]);
    }
    let typed_level = typed_level.expect("validated level");
    if typed != "%p" && property.level(typed_level).is_none() {
        return Ok(vec![disabled_directive(
            request,
            &typed,
            "Priority",
            "Choose a configured level",
            "priority",
            property.level_error(typed_level),
        )]);
    }

    let query = request
        .field
        .query
        .strip_prefix('p')
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut levels = Vec::new();
    if typed != "%p" {
        levels.push((typed_level, true));
    }
    for number in 1..=property.level_count() as u64 {
        if typed != "%p" && number == typed_level {
            continue;
        }
        if !query.is_empty() && !number.to_string().starts_with(&query) {
            continue;
        }
        levels.push((number, false));
    }

    Ok(levels
        .into_iter()
        .filter_map(|(number, echo)| {
            let level = property.level(number)?;
            let token = if echo { typed.clone() } else { format!("%p{number}") };
            let start = crate::native::capture::scheduled_date_string(
                request.today,
                level.min_days(),
            );
            let end = crate::native::capture::scheduled_date_string(
                request.today,
                level.max_days(),
            );
            let mut detail = match (start, end) {
                (Ok(start), Ok(end)) => format!(
                    "Sets {} priority ({}) and schedules within {}–{}; the roll is recorded in Schedule Log.",
                    level.label(),
                    level.value(),
                    format_weekday_date(&start),
                    format_weekday_date(&end),
                ),
                (Err(error), _) | (_, Err(error)) => error.message,
            };
            if let Some(schedule) = same_line_token(request, SpanKind::Schedule) {
                detail = format!(
                    "Sets {} priority ({}); explicit schedule {schedule} keeps its date, with no roll or Schedule Log.",
                    level.label(),
                    level.value()
                );
            }
            let mut row = stage_two_task_candidate(
                request,
                &token,
                level.label(),
                &format!("{} · {}", level.label(), level.value()),
                "priority",
                detail,
            );
            if !echo {
                row.token = token;
            }
            Some(row)
        })
        .collect())
}

fn stage_two_task_candidate(
    request: &DirectiveRequest<'_>,
    token: &str,
    name: &str,
    summary: &str,
    kind: &'static str,
    detail: String,
) -> DirectiveCandidate {
    let disabled = task_directive_refusal(request, token);
    let replacement = if disabled.is_some() {
        String::new()
    } else {
        token.to_string()
    };
    let cursor_after = if replacement.is_empty() {
        request.field.replacement.0
    } else {
        request.field.replacement.0 + replacement.len()
    };
    candidate(
        token,
        name.to_string(),
        summary.to_string(),
        Some("task"),
        Some(kind),
        Some(detail),
        disabled,
        replacement,
        None,
        cursor_after,
    )
}

fn disabled_directive(
    request: &DirectiveRequest<'_>,
    token: &str,
    name: &str,
    summary: &str,
    kind: &'static str,
    reason: String,
) -> DirectiveCandidate {
    candidate(
        token,
        name.to_string(),
        summary.to_string(),
        Some("task"),
        Some(kind),
        Some(reason.clone()),
        Some(reason),
        String::new(),
        None,
        request.field.replacement.0,
    )
}

fn current_token(request: &DirectiveRequest<'_>) -> String {
    request
        .raw_text
        .get(request.field.replacement.0..request.field.replacement.1)
        .unwrap_or("%")
        .to_string()
}

fn occurrence_error(
    occurrence: &capture_language::DirectiveOccurrence,
) -> Option<String> {
    match occurrence {
        capture_language::DirectiveOccurrence::Invalid { message, .. } => {
            Some(message.clone())
        }
        _ => None,
    }
}

fn candidate_item(
    request: &DirectiveRequest<'_>,
    token: &str,
) -> Option<EditorItemParse> {
    let mut probe = request.raw_text.to_string();
    probe.replace_range(
        request.field.replacement.0..request.field.replacement.1,
        token,
    );
    capture_language::parse_for_editor_with(&probe, &request.options)
        .items
        .into_iter()
        .find(|item| item.index == request.item_index)
}

fn probe_refusal(
    request: &DirectiveRequest<'_>,
    token: &str,
) -> Option<String> {
    probe_refusal_with(request, token, candidate_item(request, token).as_ref())
}

/// [`probe_refusal`] over an already-parsed probe item, so a row that
/// also reads the probe (the `%c` destination) parses the draft once.
fn probe_refusal_with(
    request: &DirectiveRequest<'_>,
    token: &str,
    item: Option<&EditorItemParse>,
) -> Option<String> {
    let item = item?;
    let line = request.line?;
    let delta = token.len() as isize
        - (request.field.replacement.1 - request.field.replacement.0) as isize;
    let line_end = line.end.checked_add_signed(delta)?;
    let target = (
        request.field.replacement.0,
        request.field.replacement.0 + token.len(),
    );
    capture_language::clip_placement::line_error_at(
        item,
        target,
        (line.start, line_end),
    )
    .map(|diagnostic| diagnostic.message.clone())
}

fn task_directive_refusal(
    request: &DirectiveRequest<'_>,
    token: &str,
) -> Option<String> {
    let Some(family) = capture_language::task_directive_family(token) else {
        return Some("Choose a task directive.".to_string());
    };
    if let Some(line) = request.line
        && capture_language::has_other_task_family_on_line(
            line.text,
            line.start,
            request.field.replacement.0..request.field.replacement.1,
            family,
        )
    {
        return capture_language::duplicate_task_family_message(family);
    }
    let item = candidate_item(request, token);
    if let Some(reason) = probe_refusal(request, token) {
        return Some(reason);
    }
    let Some(item) = item else {
        return Some(
            "Complete the capture item before choosing a task directive."
                .to_string(),
        );
    };
    if token.starts_with("%f") {
        if let Some(reason) =
            crate::native::freshness::fresh_policy::reject_editor_shape(
                &item, token,
            )
        {
            return Some(reason);
        }
        let body = request.line.map(|line| line.text).unwrap_or(&item.body);
        if let Some(reason) =
            crate::native::freshness::fresh_policy::reject_scope(
                item.route.as_deref(),
                body,
                token,
            )
        {
            return Some(reason);
        }
        if item.mode == EditorMode::PomodoroTask
            && !item.body.trim().is_empty()
            && let Some(reason) =
                crate::native::freshness::fresh_policy::reject_link_modifiers(
                    token,
                    item.pomodoro_start.is_some(),
                    item.pomodoro_close.is_some(),
                    item.section.is_some(),
                )
        {
            return Some(reason);
        }
        if token == "%f0" {
            let has_star = item
                .blocked_tasks
                .iter()
                .any(|entry| entry.start < item.end && item.start < entry.end);
            if let Some(reason) =
                crate::native::freshness::fresh_policy::reject_ready_promotion(
                    has_star,
                )
            {
                return Some(reason);
            }
        }
    }
    if token.starts_with("%p") {
        if let Some(property) = request.priority {
            if let capture_language::DirectiveOccurrence::Complete {
                kind: capture_language::DirectiveKind::Priority { level },
                ..
            } = capture_language::classify_completion_token(token)
                && property.level(level).is_none()
            {
                return Some(property.level_error(level));
            }
        } else if let Some(error) = request.priority_error {
            return Some(error.to_string());
        }
    }
    if token.starts_with("%z")
        && let Some(reason) = snooze_target_refusal(request, &item)
    {
        return Some(reason);
    }
    None
}

fn snooze_target_refusal(
    request: &DirectiveRequest<'_>,
    item: &EditorItemParse,
) -> Option<String> {
    use crate::native::snooze::{
        plan::{self, TaskFact},
        state::{TaskIdentity, TaskState},
    };

    if creates_new_task(item) {
        return None;
    }

    let (Some(route), Some(block_id)) =
        (item.route.as_deref(), item.block_id.as_deref())
    else {
        return Some(
            crate::native::snooze::plan::AddRefusal::NotTask
                .message()
                .to_string(),
        );
    };
    let resolver = crate::native::vault_links::VaultLinkResolver::new(
        request.bob_dir.to_path_buf(),
    );
    let relative = match resolver.resolve(Path::new(""), route) {
        crate::native::vault_links::LinkResolution::Found(path) => path,
        _ => {
            return Some(format!(
                "snooze target @{route} must resolve to one note"
            ));
        }
    };
    let contents = match fs::read_to_string(request.bob_dir.join(&relative)) {
        Ok(contents) => contents,
        Err(error) => {
            return Some(format!(
                "could not read snooze target @{route}: {error}"
            ));
        }
    };
    let settings = crate::native::note_tasks::read_settings(request.bob_dir);
    let scan = crate::native::note_tasks::scan(&contents, &settings);
    let task = match scan.lookup_capture_task(route, block_id) {
        Ok(task) => task,
        Err(error) => return Some(error),
    };
    let line = contents.lines().nth(task.line_index).unwrap_or_default();
    if let Some(event) = crate::native::event_task::event_task_at(
        &relative,
        &contents,
        task.line_index,
    ) {
        return Some(format!(
            "Event Tasks wait on their own clock ({})",
            event.span.text()
        ));
    }
    let status = match task.status_type {
        crate::native::note_tasks::TaskStatusType::Done => 'x',
        crate::native::note_tasks::TaskStatusType::Cancelled => '-',
        _ => task.status_symbol,
    };
    let scheduled_later =
        crate::native::task_status_hooks::task_metadata(line, Some(block_id))
            .scheduled
            .is_some_and(|date| date > request.today);
    let fact = TaskFact {
        identity: TaskIdentity {
            route: relative.clone(),
            block_id: block_id.to_string(),
        },
        path: relative,
        contents,
        line_index: task.line_index,
        state: TaskState {
            status,
            is_task: task.status_type
                != crate::native::note_tasks::TaskStatusType::NonTask,
            is_event: false,
        },
        blocked: status == '?' || scheduled_later,
        type_key: None,
        type_name: None,
        link_text: format!("[[{route}#^{block_id}]]"),
    };
    plan::refuse_add_target(&fact)
        .err()
        .map(|error| error.message().to_string())
}

fn has_other_item_directive_on_line(
    request: &DirectiveRequest<'_>,
    token: &str,
) -> bool {
    let Some(item) = candidate_item(request, token) else {
        return false;
    };
    item.spans.iter().any(|span| {
        span.kind == SpanKind::Directive
            && request.line.is_some_and(|line| {
                span.start >= line.start && span.end <= line.end
            })
            && request
                .raw_text
                .get(span.start..span.end)
                .is_some_and(|existing| existing == token)
            && (span.start, span.end) != request.field.replacement
    })
}

/// The clip directive that saves text as a linked file.
const CLIP_FILE_TOKEN: &str = "%c!";

/// The clip directive an editor expands while the draft is typed.
const CLIP_EXPAND_TOKEN: &str = "%c*";

/// A clip row's count hint: alone, and after its destination.
type ClipCountHints = (&'static str, &'static str);

const CLIP_COUNT_HINTS: ClipCountHints = (
    "Add a count, such as `%c3`, to paste the last three clips.",
    "`%c3` for the last three clips",
);
const CLIP_FILE_COUNT_HINTS: ClipCountHints = (
    "Add a count before the `!`, such as `%c3!`, to save the last three clips.",
    "`%c3!` for the last three clips",
);
const CLIP_EXPAND_COUNT_HINTS: ClipCountHints = (
    "Add a count before the `*`, such as `%c3*`, to expand the last three clips.",
    "`%c3*` for the last three clips",
);

/// What every clip row on the caret's line shares.
struct ClipRowFacts {
    /// Where the clip lands, in the `%n` style, when the line accepts one.
    destination: Option<String>,
    /// The commit's own refusal sentence, when it does not.
    disabled: Option<String>,
}

impl ClipRowFacts {
    /// The row's detail: the destination, then the short count hint. A
    /// refused or unparsed probe keeps only the hint.
    fn detail(&self, (alone, short): ClipCountHints) -> String {
        match &self.destination {
            Some(destination) => format!("→ {destination} · {short}"),
            None => alone.to_string(),
        }
    }
}

/// Probe a plain `%c` at the caret once. Pure: it reads only that parse,
/// never the vault or clipboard.
fn clip_row_facts(request: &DirectiveRequest<'_>) -> ClipRowFacts {
    const TOKEN: &str = "%c";
    let probe = candidate_item(request, TOKEN);
    let refusal = probe_refusal_with(request, TOKEN, probe.as_ref());
    let start = request.field.replacement.0;
    let end = start + TOKEN.len();
    let destination = probe
        .as_ref()
        .filter(|item| {
            refusal.is_none() && start >= item.start && end <= item.end
        })
        .map(|item| {
            capture_language::clip_placement::editor_clip_destination(
                item, start, end,
            )
        });
    let disabled = if has_other_clip_on_line(request) {
        Some(capture_language::clip_placement::same_line_clip_duplicate_error())
    } else if request.template.directive.is_some() {
        Some(
            "A template can't capture the clipboard: `%c` would repeat once per row."
                .to_string(),
        )
    } else {
        refusal
    };
    ClipRowFacts {
        destination,
        disabled,
    }
}

/// Whether the caret's physical line already carries a `%c` site outside
/// the completion range: an item may hold many, a line at most one.
fn has_other_clip_on_line(request: &DirectiveRequest<'_>) -> bool {
    let Some(item) = request.item else {
        return false;
    };
    let Some(line) = request.line else {
        return false;
    };
    item.spans.iter().any(|span| {
        span.kind == SpanKind::Directive
            && span.start >= line.start
            && span.end <= line.end
            && (span.start, span.end) != request.field.replacement
            && request
                .raw_text
                .get(span.start..span.end)
                .is_some_and(capture_language::clip_placement::is_clip_token)
    })
}

fn same_line_token(
    request: &DirectiveRequest<'_>,
    kind: SpanKind,
) -> Option<String> {
    let item = request.item?;
    let line = request.line?;
    item.spans
        .iter()
        .find(|span| {
            span.kind == kind
                && span.start >= line.start
                && span.end <= line.end
                && (span.start, span.end) != request.field.replacement
        })
        .and_then(|span| request.raw_text.get(span.start..span.end))
        .map(str::to_string)
}

fn schedule_stage_one_detail(today: NaiveDate) -> String {
    crate::native::capture::scheduled_date_string(today, 1)
        .map(|date| {
            format!("Default: tomorrow, {}.", format_weekday_date(&date))
        })
        .unwrap_or_else(|error| error.message)
}

fn priority_stage_one_detail(request: &DirectiveRequest<'_>) -> String {
    if let Some(error) = request.priority_error {
        return error.to_string();
    }
    if let Some(priority) = same_line_token(request, SpanKind::Schedule) {
        return format!(
            "The explicit schedule {priority} wins; priority will not roll a date or write Schedule Log."
        );
    }
    let Some(level) = request.priority.and_then(|property| property.level(1))
    else {
        return "Priority configuration unavailable.".to_string();
    };
    priority_level_detail(
        request.today,
        level.label(),
        level.value(),
        level.min_days(),
        level.max_days(),
    )
}

fn fresh_stage_one_detail(request: &DirectiveRequest<'_>) -> String {
    if let Some(error) = request.freshness_error {
        return format!("Freshness cadence unavailable: {error}");
    }
    let (next, ready) = fresh_details(request);
    format!("{next} {ready}")
}

fn fresh_details(request: &DirectiveRequest<'_>) -> (String, String) {
    let Some(config) = request.freshness else {
        let error = request
            .freshness_error
            .unwrap_or("configuration unavailable");
        return (
            format!("Next cadence unavailable: {error}"),
            format!("Ready cadence unavailable: {error}"),
        );
    };
    let next = match config.next_interval {
        None => "Next isn't walked.".to_string(),
        Some(days) => {
            match request.today.checked_add_days(Days::new(u64::from(days))) {
                Some(date) => format!(
                    "Reviewed now; Next returns to NEXT in {days} {} ({}).",
                    if days == 1 { "day" } else { "days" },
                    date.format("%a %Y-%m-%d")
                ),
                None => "Next return date is out of range.".to_string(),
            }
        }
    };
    let raw_refresh = destination_task_refresh(request);
    let note_refresh = crate::native::freshness::state::parse_note_refresh(
        raw_refresh.as_deref(),
    )
    .0;
    let task_refresh = request
        .line
        .map(|line| {
            crate::native::freshness::placement::read_freshness(
                line.text,
                request.today,
            )
            .refresh
        })
        .flatten();
    let (interval, _) = crate::native::freshness::state::interval_for(
        task_refresh,
        note_refresh,
        config,
    );
    let ready = match request
        .today
        .checked_add_days(Days::new(u64::from(interval)))
    {
        Some(date) => format!(
            "Ready writes P0 and becomes due for ROTTEN review in {interval} {} ({}).",
            if interval == 1 { "day" } else { "days" },
            date.format("%a %Y-%m-%d")
        ),
        None => "Ready's ROTTEN date is out of range.".to_string(),
    };
    (next, ready)
}

fn destination_task_refresh(request: &DirectiveRequest<'_>) -> Option<String> {
    let route = request
        .item
        .and_then(|item| item.route.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| crate::native::capture::inbox_route().to_string());
    let relative = match crate::native::vault_links::VaultLinkResolver::new(
        request.bob_dir.to_path_buf(),
    )
    .resolve(Path::new(""), &route)
    {
        crate::native::vault_links::LinkResolution::Found(path) => path,
        _ => return None,
    };
    let path = request.bob_dir.join(relative);
    let contents = fs::read_to_string(path).ok()?;
    let frontmatter = crate::native::projects::parse_frontmatter(&contents)?;
    crate::native::projects::frontmatter_value(&frontmatter, "task_refresh")
        .map(str::to_string)
}

fn format_weekday_date(date: &str) -> String {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|date| date.format("%A %Y-%m-%d").to_string())
        .unwrap_or_else(|_| date.to_string())
}

fn priority_level_detail(
    today: NaiveDate,
    label: &str,
    value: &str,
    min_days: u64,
    max_days: u64,
) -> String {
    let start = crate::native::capture::scheduled_date_string(today, min_days);
    let end = crate::native::capture::scheduled_date_string(today, max_days);
    match (start, end) {
        (Ok(start), Ok(end)) => format!(
            "{} priority ({value}) schedules between {} and {}; the roll is recorded in Schedule Log.",
            label,
            format_weekday_date(&start),
            format_weekday_date(&end)
        ),
        (Err(error), _) | (_, Err(error)) => error.message,
    }
}

pub(super) fn bare_url_reference(
    raw_text: &str,
    field: &CompletionField,
    item: &EditorItemParse,
    policy: &UrlRoutingPolicy,
) -> bool {
    let Some(item_text) = raw_text.get(item.start..item.end) else {
        return false;
    };
    if item_text.lines().count() != 1 {
        return false;
    }
    let Some(line) = capture_language::split_physical_lines(raw_text)
        .into_iter()
        .find(|line| {
            field.replacement.0 >= line.start && field.replacement.1 <= line.end
        })
    else {
        return false;
    };
    let local_start = field.replacement.0 - line.start;
    let local_end = field.replacement.1 - line.start;
    let Some(mut text) = line.text.get(..).map(str::to_owned) else {
        return false;
    };
    if !text.is_char_boundary(local_start) || !text.is_char_boundary(local_end)
    {
        return false;
    }
    text.replace_range(
        local_start..local_end,
        &" ".repeat(local_end - local_start),
    );
    let mut tokens = text.split_whitespace().collect::<Vec<_>>();
    // A route menu serves every order the claim reads, `%l` included. While
    // a directive is being typed, a finished `%l` would make it a second one.
    if field.context == CompletionContext::Route
        && let Some(listen) = tokens.iter().position(|token| *token == "%l")
    {
        tokens.remove(listen);
    }
    let (url, route) = match tokens.as_slice() {
        [url] => (*url, None),
        [left, right] => {
            if classify_token(left).is_some() {
                (*left, Some(*right))
            } else if classify_token(right).is_some() {
                (*right, Some(*left))
            } else {
                return false;
            }
        }
        _ => return false,
    };
    if let Some(route) = route {
        let Some(route) = route.strip_prefix('@') else {
            return false;
        };
        // An empty route is the bare `@` picker trigger. It still belongs to
        // the preceding URL item and must receive reference-aware candidates.
        if !route.is_empty() && !capture_language::is_route_token(route) {
            return false;
        }
    }
    classify_token(url)
        .is_some_and(|intent| policy.admits(&intent, RoutingEntry::Capture))
}

struct NotebookCreateOffer {
    name: &'static str,
    summary: &'static str,
    detail: String,
}

/// Classify the candidate draft with the same parser and notebook
/// policy as strict capture. On a complete caret-sealed notebook
/// creation shape, offer the notebook `%n` row independent of Pomodoro
/// availability. All other shapes (colon seals, incomplete seals,
/// `#name` after the seal, duplicates) fall back to the ordinary
/// Pomodoro row via `None`.
fn notebook_create_offer(
    raw_text: &str,
    field: &CompletionField,
    item_index: usize,
    options: &capture_language::EditorParseOptions<'_>,
) -> Option<NotebookCreateOffer> {
    let mut probe = raw_text.to_string();
    probe.replace_range(field.replacement.0..field.replacement.1, "%n");
    let parsed = capture_language::parse_for_editor_with(&probe, options);
    let item = parsed
        .items
        .into_iter()
        .find(|item| item.index == item_index)?;
    if item.mode != EditorMode::NotebookCreate {
        return None;
    }
    // Complete caret seals only: incomplete seals, colon seals, and
    // `#name` suffixes never reach `NotebookCreate` mode, so they keep
    // the ordinary refusal path.
    let marker = probe_item_creation_marker(&probe, &item)?;
    Some(NotebookCreateOffer {
        name: "New notebook",
        summary: "Create a notebook",
        detail: format!("→ {marker} · the item text becomes its summary"),
    })
}

/// Best-effort `@parent^id@` marker text for the `%n` detail line.
/// Falls back to the generic creation copy when the marker cannot be
/// sliced cleanly.
fn probe_item_creation_marker(
    probe: &str,
    item: &capture_language::EditorItemParse,
) -> Option<String> {
    let item_text = probe.get(item.start..item.end)?;
    // Find the first `@...^...@` token: the complete caret seal.
    let at = item_text.find('@')?;
    let after_at = item_text.get(at..)?;
    let caret = after_at.find('^')?;
    let after_caret = after_at.get(caret + 1..)?;
    let seal = after_caret.find('@')?;
    let marker = after_at.get(..caret + 1 + seal + 1)?.trim().to_string();
    (!marker.is_empty()).then_some(marker)
}

fn leading_marker(raw_text: &str, field: &CompletionField) -> bool {
    let Some(line) = capture_language::split_physical_lines(raw_text)
        .into_iter()
        .find(|line| {
            field.replacement.0 >= line.start && field.replacement.0 <= line.end
        })
    else {
        return false;
    };
    let Some(prefix_end) = field.replacement.0.checked_sub(line.start) else {
        return false;
    };
    let Some(prefix) = line.text.get(..prefix_end) else {
        return false;
    };
    let prefix = prefix.trim_start();
    let body_prefix = prefix
        .strip_prefix("- ")
        .or_else(|| prefix.strip_prefix("* "))
        .or_else(|| prefix.strip_prefix("+ "))
        .unwrap_or(prefix);
    body_prefix.trim().is_empty()
}

struct PomodoroNoteTarget {
    detail: String,
    disabled: Option<String>,
}

fn pomodoro_note_target(bob_dir: &Path) -> PomodoroNoteTarget {
    let day_file = pomodoro::day_file_for(bob_dir);
    let Ok(contents) = fs::read_to_string(&day_file) else {
        return no_pomodoro("No eligible Pomodoro in today's daily note.");
    };
    let pick = match select_default_pomodoro_line(
        &contents,
        DefaultPomodoroSelection::CurrentOrLastCompleted,
    ) {
        Ok(pick) => pick,
        Err(error) => {
            return no_pomodoro(map_pomodoro_note_error(&error.message))
        }
    };
    let scan = capture_pomodoros::scan(&contents);
    let entry = scan
        .entries
        .iter()
        .find(|entry| entry.line == pick.index + 1);
    let detail = if let Some(entry) = entry.filter(|entry| {
        entry.time_range.is_some()
            || entry.name.as_deref().is_some_and(|name| !name.is_empty())
    }) {
        format!("→ {}", pomodoro_target_label(entry))
    } else {
        let state = match pick.branch {
            DefaultPomodoroBranch::TimedOpen => "running",
            DefaultPomodoroBranch::LastCompleted => "last completed",
            DefaultPomodoroBranch::FirstOpen => "planned",
        };
        format!("→ {} · {state}", pick.task_text)
    };
    PomodoroNoteTarget {
        detail,
        disabled: None,
    }
}

fn map_pomodoro_note_error(message: &str) -> &str {
    match message {
        "Bob daily note has no Pomodoros section" => {
            "Today's daily note has no Pomodoros section."
        }
        "Bob daily note has multiple open timed Pomodoros" => {
            "Today's note has multiple open timed Pomodoros."
        }
        "Bob daily note has no eligible Pomodoro" => {
            "Today's daily note has no eligible Pomodoro."
        }
        other => other,
    }
}

fn no_pomodoro(reason: &str) -> PomodoroNoteTarget {
    PomodoroNoteTarget {
        detail: format!("No Pomodoro · {reason}"),
        disabled: Some(reason.to_string()),
    }
}

fn pomodoro_target_label(entry: &PomodoroEntry) -> String {
    let name = entry
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or("unnamed");
    let time = entry.time_range.as_deref().map(format_time_range);
    let state = if entry.is_current {
        "running"
    } else if entry.state == PomodoroState::Completed {
        "last completed"
    } else {
        "planned"
    };
    match time {
        Some(time) => format!("{time} {name} · {state}"),
        None => format!("{name} · {state}"),
    }
}

fn format_time_range(range: &str) -> String {
    let Some((start, end)) = range.split_once('-') else {
        return range.to_string();
    };
    if start.len() == 4
        && end.len() == 4
        && start.bytes().all(|byte| byte.is_ascii_digit())
        && end.bytes().all(|byte| byte.is_ascii_digit())
    {
        format!(
            "{}:{}–{}:{}",
            &start[..2],
            &start[2..],
            &end[..2],
            &end[2..]
        )
    } else {
        range.to_string()
    }
}
