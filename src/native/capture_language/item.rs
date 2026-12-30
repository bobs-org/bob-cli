//! Capture-item and session-operator parsing.

use super::bare_name::*;
use super::close_log::*;
use super::close_selection::*;
use super::dependencies::*;
use super::draft::*;
use super::editor_parse::*;
use super::line::*;
use super::markers::*;
use super::model::*;
use super::move_bullet::MoveBulletHit;
use super::move_bullet::MoveBulletInvalid;
use super::pomodoro_literal::{
    canonicalize_exact_name, lex_exact_name_after_hash, opens_exact_name,
};
use super::project_relationships::{
    assign_row_relationships, parent_line_relationships,
};
use super::project_tasks::*;
use super::req_bullets::{
    invalid_child_line_message, is_deep_placeholder_row, leading_checkbox,
    LevelGate as ReqLevelGate, ReqHost, FREE_LEVELS as REQ_FREE_LEVELS,
    LIST_FREE_LEVELS as REQ_LIST_FREE_LEVELS,
};
use super::start_selection::*;
use super::tokens::*;
use crate::native::task_tags::TaskTagCatalog;
use crate::native::url_routing::{classify_token, RefIntent, RoutingEntry};

pub(super) struct ParsedCaptureItemOutcome<'a> {
    pub(super) index: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) line_start: usize,
    pub(super) line_end: usize,
    pub(super) parsed: ParsedCaptureText,
    pub(super) declarations: Vec<GlobalDeclarationToken<'a>>,
    pub(super) local_destination_marker: Option<String>,
    pub(super) list: Option<ListContext>,
    /// Set by draft assembly after one member has been resolved.
    pub(super) fanout: Option<FanoutContext>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TargetRunContext {
    pub(super) line: usize,
    pub(super) selection: super::target_runs::TargetRunSelection,
    pub(super) terminal_markers: TerminalMarkers,
    pub(super) terminal_spans:
        Vec<(super::editor_model::SpanKind, usize, usize)>,
}

fn apply_target_run_terminal_markers(
    destination: &mut TerminalMarkers,
    extracted: &TerminalMarkers,
) -> Result<(), String> {
    if let Some(offset) = extracted.scheduled_offset {
        if destination.scheduled_offset.is_some() {
            return Err(duplicate_marker_error("directive (%s)"));
        }
        destination.scheduled_offset = Some(offset);
    }
    if let Some(level) = extracted.priority_level {
        if destination.priority_level.is_some() {
            return Err(duplicate_marker_error("directive (%p)"));
        }
        destination.priority_level = Some(level);
    }
    if let Some(snooze) = extracted.snooze.clone() {
        if destination.snooze.is_some() {
            return Err(duplicate_marker_error(
                super::snooze::SNOOZE_MARKER_LABEL,
            ));
        }
        destination.snooze = Some(snooze);
    }
    if let Some(fresh) = extracted.fresh.clone() {
        if destination.fresh.is_some() {
            return Err(duplicate_marker_error("directive (%f)"));
        }
        destination.fresh = Some(fresh);
    }
    super::line::absorb_task_tags(
        &mut destination.task_tags,
        &extracted.task_tags,
    )?;
    if let Some(retired) = extracted.retired.first() {
        return Err(retired_marker_error(retired));
    }
    destination
        .priority_escapes
        .extend(extracted.priority_escapes.iter().copied());
    Ok(())
}

fn apply_task_directives_to_markers(
    markers: &mut TerminalMarkers,
    occurrences: &[super::directive::DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
    child_line: bool,
    tag_catalog: &TaskTagCatalog,
) -> Result<(), String> {
    let (_, errors) = super::directive::apply_line_task_directives(
        markers,
        occurrences,
        line_start,
        line_end,
        child_line,
        tag_catalog,
    );
    super::directive::first_line_task_error(&errors)
}

/// A child whose body is only `%s` / `%p` / `%z` classifies as empty after
/// masking. Apply those directives (child `%z` still refuses first) and
/// then report the emptied line.
fn refuse_empty_child_task_directives(
    occurrences: &[super::directive::DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
    line_number: usize,
    tag_catalog: &TaskTagCatalog,
) -> Result<(), String> {
    if !super::directive::line_has_task_occurrence(
        occurrences,
        line_start,
        line_end,
    ) {
        return Ok(());
    }
    let mut markers = TerminalMarkers::default();
    apply_task_directives_to_markers(
        &mut markers,
        occurrences,
        line_start,
        line_end,
        true,
        tag_catalog,
    )?;
    Err(empty_child_after_markers_error(line_number))
}

/// Masking blanks `%s` / `%p` / `%z` before the move-bullet scan, so a
/// complete `^id` / `:id` that also carried a task directive still counts
/// as extra-on-move, matching retired trailing `s:` / `$` extras.
pub(super) fn overlay_task_directives_on_move(
    hit: Option<MoveBulletHit>,
    occurrences: &[super::directive::DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
) -> Option<MoveBulletHit> {
    let hit = hit?;
    if !matches!(hit, MoveBulletHit::Complete { .. }) {
        return Some(hit);
    }
    let Some(occurrence) = super::directive::first_task_occurrence_on_line(
        occurrences,
        line_start,
        line_end,
    ) else {
        return Some(hit);
    };
    Some(MoveBulletHit::Invalid {
        code: "move_bullet_marker",
        kind: MoveBulletInvalid::Marker {
            token: super::directive::display_token(occurrence),
        },
        span: occurrence.span().clone(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CaptureItemParseError {
    pub(super) code: Option<&'static str>,
    pub(super) message: String,
    /// One-based capture item plus the offending absolute UTF-8 byte span,
    /// when a claimed merge-in conflict identifies a source token.
    pub(super) item: Option<usize>,
    pub(super) span: Option<(usize, usize)>,
}

impl CaptureItemParseError {
    fn generic(message: String) -> Self {
        Self {
            code: None,
            message,
            item: None,
            span: None,
        }
    }

    pub(crate) fn coded(code: &'static str, message: String) -> Self {
        Self {
            code: Some(code),
            message,
            item: None,
            span: None,
        }
    }

    pub(crate) fn coded_at(
        code: &'static str,
        message: String,
        span: Option<(usize, usize)>,
    ) -> Self {
        Self {
            code: Some(code),
            message,
            item: None,
            span,
        }
    }
}

impl From<String> for CaptureItemParseError {
    fn from(message: String) -> Self {
        Self::generic(message)
    }
}

/// Attempt run-aware parent-line resolution. A one-member or literal line
/// falls back to the established singleton parser; a selected run carries
/// its extracted terminal evidence alongside the member selection.
fn try_resolve_parent_target_run<'a>(
    mut tokens: Vec<Token<'a>>,
    detect_route: bool,
    priority_level_count: Option<u32>,
) -> Option<
    Result<
        (
            LineOutcome<'a>,
            super::target_runs::TargetRunSelection,
            Vec<(super::editor_model::SpanKind, usize, usize)>,
        ),
        CaptureItemParseError,
    >,
> {
    use super::target_runs;
    let declarations = take_global_declarations(&mut tokens);
    let (markers, terminal_spans) =
        target_runs::extract_terminal_markers_crossing_runs_with(
            &mut tokens,
            priority_level_count,
        );
    if tokens.is_empty() {
        return None;
    }
    let refusal =
        target_runs::detect_target_refusals(&tokens, true, detect_route);
    if let Some((code, message, _)) =
        target_runs::strict_refusal_parts(&refusal)
    {
        return Some(Err(CaptureItemParseError::coded(code, message)));
    }
    let selection =
        target_runs::select_target_run(&tokens, true, detect_route)?;
    if selection.members.len() < 2 {
        return None;
    }
    if markers.snooze.is_some() {
        return Some(Err(CaptureItemParseError::generic(
            super::snooze::snooze_multi_target_error(),
        )));
    }
    if let Some(retired) = markers.retired.first() {
        return Some(Err(CaptureItemParseError::generic(
            retired_marker_error(retired),
        )));
    }
    if let Err(message) =
        target_runs::validate_selected_members(&selection.members)
    {
        return Some(Err(CaptureItemParseError::generic(message)));
    }
    let first_text = selection.members.first()?.marker_text.clone();
    let route_token = match parse_terminal_route_token(&first_text) {
        Ok(Some(token)) => token,
        Ok(None) => return None,
        Err(message) => {
            return Some(Err(CaptureItemParseError::generic(message)))
        }
    };
    // Body is everything outside the selected run; the run is contiguous.
    let first_start = selection.members.first()?.token_index;
    let last_end = selection.members.last()?.token_index + 1;
    // Recompute run span on the post-extraction token list by matching the
    // selected absolute byte ranges back to positions.
    let mut run_positions = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if selection.members.iter().any(|member| {
            member.start == token.start && member.end == token.end
        }) {
            run_positions.push(index);
        }
    }
    let (run_start, run_end) =
        match (run_positions.first(), run_positions.last()) {
            (Some(first), Some(last)) => (*first, last + 1),
            _ => (first_start.min(tokens.len()), last_end.min(tokens.len())),
        };
    let remaining: Vec<Token<'a>> = tokens
        .iter()
        .enumerate()
        .filter(|(index, _)| *index < run_start || *index >= run_end)
        .map(|(_, token)| *token)
        .collect();
    let body = join_parse_tokens(&remaining, &markers.priority_escapes);
    Some(Ok((
        LineOutcome {
            body,
            markers,
            route: Some(LineRoute {
                token: route_token,
                marker_text: first_text,
            }),
            declarations,
        },
        selection,
        terminal_spans,
    )))
}

/// Attempt run-aware child-line resolution (trailing runs only). Whole-line
/// child runs fall back to the singleton path so existing empty-child
/// diagnostics stay unchanged.
fn try_resolve_child_target_run<'a>(
    mut tokens: Vec<Token<'a>>,
    detect_route: bool,
    priority_level_count: Option<u32>,
) -> Option<
    Result<
        (
            LineOutcome<'a>,
            super::target_runs::TargetRunSelection,
            Vec<(super::editor_model::SpanKind, usize, usize)>,
        ),
        CaptureItemParseError,
    >,
> {
    use super::target_runs;
    let declarations = take_global_declarations(&mut tokens);
    let (markers, terminal_spans) =
        target_runs::extract_terminal_markers_crossing_runs_with(
            &mut tokens,
            priority_level_count,
        );
    if tokens.is_empty() {
        return None;
    }
    let refusal =
        target_runs::detect_target_refusals(&tokens, false, detect_route);
    if let Some((code, message, _)) =
        target_runs::strict_refusal_parts(&refusal)
    {
        return Some(Err(CaptureItemParseError::coded(code, message)));
    }
    let selection =
        target_runs::select_target_run(&tokens, false, detect_route)?;
    if selection.members.len() < 2 {
        return None;
    }
    if markers.snooze.is_some() {
        return Some(Err(CaptureItemParseError::generic(
            super::snooze::snooze_multi_target_error(),
        )));
    }
    if selection.position == target_runs::TargetRunPosition::WholeLine {
        return None;
    }
    if let Some(retired) = markers.retired.first() {
        return Some(Err(CaptureItemParseError::generic(
            retired_marker_error(retired),
        )));
    }
    if let Err(message) =
        target_runs::validate_selected_members(&selection.members)
    {
        return Some(Err(CaptureItemParseError::generic(message)));
    }
    let first_text = selection.members.first()?.marker_text.clone();
    let route_token = match parse_terminal_route_token(&first_text) {
        Ok(Some(token)) => token,
        Ok(None) => return None,
        Err(message) => {
            return Some(Err(CaptureItemParseError::generic(message)))
        }
    };
    let mut run_positions = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if selection.members.iter().any(|member| {
            member.start == token.start && member.end == token.end
        }) {
            run_positions.push(index);
        }
    }
    let (run_start, run_end) =
        match (run_positions.first(), run_positions.last()) {
            (Some(first), Some(last)) => (*first, last + 1),
            _ => return None,
        };
    let remaining: Vec<Token<'a>> = tokens
        .iter()
        .enumerate()
        .filter(|(index, _)| *index < run_start || *index >= run_end)
        .map(|(_, token)| *token)
        .collect();
    let body = join_parse_tokens(&remaining, &markers.priority_escapes);
    Some(Ok((
        LineOutcome {
            body,
            markers,
            route: Some(LineRoute {
                token: route_token,
                marker_text: first_text,
            }),
            declarations,
        },
        selection,
        terminal_spans,
    )))
}

/// Refuse dependency modifiers on Pomodoro operator items (close, start,
/// adjustment, shift) before any other item parser: they have no
/// unambiguous single task owner, so the whole batch rolls back instead of
/// capturing without the prerequisites. A remaining bare `^route:id` is an
/// owner alias, not an operator.
fn reject_operator_dependencies(
    item: &CaptureItem<'_>,
    parent_line: &ItemLine<'_>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    sigil: u8,
) -> Result<(), String> {
    // A claimed operator refuses even when its own shape is broken: the
    // item is operator-shaped, so its own diagnostic would hide the
    // refused dependency combination.
    let claimed = |result: Result<
        Option<ParsedCaptureItemOutcome<'_>>,
        String,
    >| { !matches!(result, Ok(None)) };
    if claimed(parse_pomodoro_equals_item(
        item,
        parent_line,
        forced_route,
        forced_section,
        &[],
    )) || claimed(parse_pomodoro_adjust_item(
        item,
        parent_line,
        forced_route,
        forced_section,
    )) || claimed(parse_pomodoro_link_item(
        item,
        parent_line,
        forced_route,
        forced_section,
    )) {
        return Err(operator_relation_error(sigil));
    }
    Ok(())
}

/// Resolve a plain `@route` token to its route name. Returns `None`
/// unless the token is exactly `@route` (case-insensitive) with no `#`
/// section or other suffix, the parsed kind is `Task`, and the route is
/// a known route token.
pub(super) fn plain_ref_route(text: &str) -> Option<String> {
    let parsed = parse_route_token(text)?;
    let route = parsed.route?;
    if !matches!(parsed.kind, CaptureKind::Task) {
        return None;
    }
    if text.to_ascii_lowercase() != format!("@{route}") {
        return None;
    }
    if !is_route_token(&route) {
        return None;
    }
    Some(route)
}

/// Claim a whole-item bare URL as a reference item when the routing
/// policy admits it. Runs after the operator claims and before the generic
/// `resolve_line`, so any operator-shaped text keeps its existing meaning.
///
/// An admitted bare URL is a reference when it has exactly one ordinary
/// leading or trailing `@route`, a forced `-r` route, or no route at all
/// (the default inbox; a plain `@@route` declaration upgrades it to a
/// global parent during draft resolution). When `listen` is true (the
/// `%l` directive was typed) the claim produces a listen reference;
/// otherwise it produces a plain reference. The body/URL intent excludes
/// the route token. Policy-gated markers (`-R`, excluded hosts, disabled
/// routing, child lines, extra words/tags, schedule/priority/clipboard,
/// dependencies, operators, task refs, destination flags beyond `-r`)
/// retain existing task or diagnostic behavior. Attached `path@`,
/// queries/fragments, and encoded forms stay unsupported and fall through.
fn claim_reference_item<'a>(
    item: &CaptureItem<'a>,
    options: &CaptureParseOptions<'_>,
    has_dependencies: bool,
    forced_route: Option<&str>,
    listen: bool,
) -> Option<ParsedCaptureItemOutcome<'a>> {
    let policy = options.url_routing?;
    if options.explicit_destination || has_dependencies || item.lines.len() != 1
    {
        return None;
    }
    let parent = item.lines.first()?.raw;
    let tokens = tokenize_with_spans(parent.text);
    // A `@@` token is a global declaration, never an inline ref parent.
    if tokens.iter().any(|token| token.text.starts_with("@@")) {
        return None;
    }
    if tokens.len() == 1 {
        let token = tokens[0];
        let intent = classify_token(token.text)?;
        if !policy.admits(&intent, RoutingEntry::Capture) {
            return None;
        }
        // A forced `-r` route is the explicit parent; otherwise the item
        // claims with no local route and draft resolution applies a plain
        // `@@route` global or leaves the default inbox.
        let kind = if listen {
            CaptureKind::Ref(RefIntent::with_listen(intent))
        } else {
            CaptureKind::Ref(RefIntent::without_listen(intent))
        };
        if let Some(forced) = forced_route {
            let route = normalize_forced_route(forced).ok()?;
            return Some(parsed_capture_item_outcome(
                item,
                ParsedCaptureText {
                    body: token.text.to_string(),
                    clip: None,
                    route: Some(route),
                    kind,
                    scheduled_offset: None,
                    priority_level: None,
                    fresh: None,
                    task_tags: Vec::new(),
                    snooze: None,
                    sub_bullets: Vec::new(),
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    type_marker: None,
                    merge_in: None,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                },
                Vec::new(),
                Some(format!("--route {forced}")),
            ));
        }
        return Some(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: token.text.to_string(),
                clip: None,
                route: None,
                kind,
                scheduled_offset: None,
                priority_level: None,
                fresh: None,
                task_tags: Vec::new(),
                snooze: None,
                sub_bullets: Vec::new(),
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            Vec::new(),
            None,
        ));
    }
    if tokens.len() == 2 {
        if forced_route.is_some() && !listen {
            return None;
        }
        if forced_route.is_some() && listen {
            // A forced route with `%l` only claims a lone URL; a second
            // token alongside the URL stays an ordinary task.
            return None;
        }
        // Exactly one URL plus exactly one ordinary `@route`, in either
        // order. Anything else (extra words, tags, markers, `+`/`:`/`#`
        // shapes) falls through to the generic task path.
        let first_intent = classify_token(tokens[0].text);
        let second_intent = classify_token(tokens[1].text);
        let (url_token, route_token) =
            if first_intent.is_some() && second_intent.is_none() {
                (tokens[0], tokens[1])
            } else if first_intent.is_none() && second_intent.is_some() {
                (tokens[1], tokens[0])
            } else {
                return None;
            };
        let intent = classify_token(url_token.text)?;
        if !policy.admits(&intent, RoutingEntry::Capture) {
            return None;
        }
        let route = plain_ref_route(route_token.text)?;
        let kind = if listen {
            CaptureKind::Ref(RefIntent::with_listen(intent))
        } else {
            CaptureKind::Ref(RefIntent::without_listen(intent))
        };
        return Some(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: url_token.text.to_string(),
                clip: None,
                route: Some(route),
                kind,
                scheduled_offset: None,
                priority_level: None,
                fresh: None,
                task_tags: Vec::new(),
                snooze: None,
                sub_bullets: Vec::new(),
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            Vec::new(),
            Some(route_token.text.to_string()),
        ));
    }
    None
}

#[cfg(test)]
pub(super) fn parse_capture_item<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
    target_run: Option<&TargetRunContext>,
) -> Result<ParsedCaptureItemOutcome<'a>, CaptureItemParseError> {
    if options.sase_blocks {
        let sase_pre = super::sase_block::pre_scan_and_mask_item_tails(item);
        let view =
            super::sase_block::masked_item_view(item, &sase_pre.masked_source);
        let outcome = parse_capture_item_with_sase(
            item,
            &view,
            Some(&sase_pre),
            forced_route,
            forced_section,
            options,
            target_run,
        )?;
        return Ok(remap_type_marker_declarations_outcome(
            outcome,
            item.source,
        ));
    }
    parse_capture_item_with_sase(
        item,
        item,
        None,
        forced_route,
        forced_section,
        options,
        target_run,
    )
}

fn remap_type_marker_declarations_outcome<'a>(
    outcome: ParsedCaptureItemOutcome<'_>,
    source: &'a str,
) -> ParsedCaptureItemOutcome<'a> {
    let declarations =
        remap_type_marker_declarations(outcome.declarations, source);
    ParsedCaptureItemOutcome {
        index: outcome.index,
        start: outcome.start,
        end: outcome.end,
        line_start: outcome.line_start,
        line_end: outcome.line_end,
        parsed: outcome.parsed,
        declarations,
        local_destination_marker: outcome.local_destination_marker,
        list: outcome.list,
        fanout: outcome.fanout,
    }
}

pub(super) fn parse_capture_item_with_sase<'a>(
    original_item: &CaptureItem<'a>,
    item: &CaptureItem<'_>,
    sase_pre: Option<&super::sase_block::SasePreScan>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
    target_run: Option<&TargetRunContext>,
) -> Result<ParsedCaptureItemOutcome<'a>, CaptureItemParseError> {
    if item.lines.is_empty()
        && let Some(sase_pre) = sase_pre
    {
        let sase_scan = super::sase_block::collect_sase_item(
            original_item,
            sase_pre,
            &[],
            options.machines,
        );
        super::sase_block::pre_check_strict_sase_item(
            &sase_scan,
            true,
            options.allow_empty_sase_preload,
        )
        .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
    }
    if let Some(retired) = item.lines.iter().find_map(|line| {
        crate::native::agent_tags::first_retired_tag(line.raw.text)
    }) {
        return Err(CaptureItemParseError::coded(
            crate::native::agent_tags::RETIRED_AGENT_TAG,
            crate::native::agent_tags::retired_capture_message(retired),
        ));
    }
    let early_outcome = if let Some(mut outcome) =
        super::notebook::claim_strict_notebook(
            item,
            forced_route,
            forced_section,
            options,
        )? {
        let occurrences =
            super::directive::collect_item_with_sase(item, options.sase_blocks);
        if let Some(sase_pre) = sase_pre {
            let sase_scan = super::sase_block::collect_sase_item(
                original_item,
                sase_pre,
                &occurrences,
                options.machines,
            );
            super::sase_block::finalize_strict_sase_block(
                &mut outcome.parsed,
                original_item,
                &sase_scan,
                options.forced_task,
                options.forced_drawer,
                options.allow_empty_sase_preload,
            )
            .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
        }
        Some((outcome, occurrences))
    } else if let Some(mut outcome) = super::record::claim_strict_record(
        item,
        forced_route,
        forced_section,
        options,
    )? {
        let occurrences =
            super::directive::collect_item_with_sase(item, options.sase_blocks);
        if let Some(sase_pre) = sase_pre {
            let sase_scan = super::sase_block::collect_sase_item(
                original_item,
                sase_pre,
                &occurrences,
                options.machines,
            );
            super::sase_block::finalize_strict_sase_block(
                &mut outcome.parsed,
                original_item,
                &sase_scan,
                options.forced_task,
                options.forced_drawer,
                options.allow_empty_sase_preload,
            )
            .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
        }
        Some((outcome, occurrences))
    } else {
        None
    };
    if let Some((outcome, occurrences)) = early_outcome {
        let outcome =
            finish_clip_ownership(outcome, item, &occurrences, false)?;
        return Ok(remap_type_marker_declarations_outcome(
            outcome,
            original_item.source,
        ));
    }
    let occurrences = super::type_marker::collect_item(item);
    let type_masked_source =
        super::type_marker::masked_source(item, &occurrences);
    let type_masked_item =
        super::type_marker::masked_item(item, &type_masked_source);
    let directive_occurrences = super::directive::collect_item_with_sase(
        &type_masked_item,
        options.sase_blocks,
    );
    let sase_scan = sase_pre.map(|pre| {
        super::sase_block::collect_sase_item(
            original_item,
            pre,
            &directive_occurrences,
            options.machines,
        )
    });
    let masked_source = super::directive::masked_source(
        &type_masked_item,
        &directive_occurrences,
    );
    let mut masked_item =
        super::directive::masked_item(&type_masked_item, &masked_source);
    let marker_only =
        super::type_marker::marker_only_child_lines(item, &occurrences);
    masked_item
        .lines
        .retain(|line| !marker_only.contains(&(line.raw.start, line.raw.end)));

    let list_clip_slot = masked_item.list.is_some()
        && masked_item.lines.first().is_some_and(|parent| {
            super::clip_placement::clip_request_in_range(
                &directive_occurrences,
                parent.raw.start,
                parent.raw.end,
            )
            .is_some()
                && normalize_task_text(parent.raw.text).is_empty()
        });
    if let Some(parent) = masked_item.lines.first()
        && normalize_task_text(parent.raw.text).is_empty()
        && occurrences.iter().any(|item| item.is_marker())
        && !list_clip_slot
    {
        return Err(type_marker_only_error(&occurrences));
    }
    // Bodyless `%n %c` and section-list parent slots carry their clip on
    // the empty parent line; let `parse_capture_item_masked` judge them
    // (it admits Pomodoro bodyless and Bullet slots, and still refuses
    // task-minting shapes with the same missing-text wording).
    let parent_has_clip = masked_item.lines.first().is_some_and(|parent| {
        super::clip_placement::clip_request_in_range(
            &directive_occurrences,
            parent.raw.start,
            parent.raw.end,
        )
        .is_some()
    });
    if let Some(sase_scan) = sase_scan.as_ref() {
        let parent_empty = masked_item.lines.first().is_none_or(|parent| {
            normalize_task_text(parent.raw.text).is_empty()
        });
        super::sase_block::pre_check_strict_sase_item(
            sase_scan,
            parent_empty,
            options.allow_empty_sase_preload,
        )
        .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
    }
    if let Some(parent) = masked_item.lines.first()
        && normalize_task_text(parent.raw.text).is_empty()
        && directive_occurrences.iter().any(|item| item.is_marker())
        && !list_clip_slot
        && !parent_has_clip
    {
        return Err(directive_only_error(
            &directive_occurrences,
            options.task_tag_catalog(),
        ));
    }

    let resolved =
        match super::directive::resolve_item_scoped(&directive_occurrences) {
            Ok(directives) => Some(directives),
            Err(error) if masked_item.list.is_some() => {
                return Err(item_scoped_error(
                    &directive_occurrences,
                    error,
                    options.task_tag_catalog(),
                ));
            }
            Err(_) => None,
        };
    let clip = masked_item.lines.first().and_then(|parent| {
        super::clip_placement::clip_request_in_range(
            &directive_occurrences,
            parent.raw.start,
            parent.raw.end,
        )
    });
    let note = resolved.as_ref().is_some_and(|directives| directives.note);
    let listen = resolved
        .as_ref()
        .is_some_and(|directives| directives.listen);
    let template = resolved
        .as_ref()
        .is_some_and(|directives| directives.template);
    if masked_item.list.is_some() {
        let mut outcome = parse_list_bullet_item(
            &masked_item,
            clip,
            note,
            listen,
            template,
            options,
            &directive_occurrences,
            true,
        )?;
        if let Some(sase_scan) = sase_scan.as_ref() {
            super::sase_block::finalize_strict_sase_block(
                &mut outcome.parsed,
                original_item,
                sase_scan,
                options.forced_task,
                options.forced_drawer,
                options.allow_empty_sase_preload,
            )
            .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
        }
        // Re-slice borrowed declarations back to the original draft text;
        // masking preserves byte offsets, so only the slices change.
        let declarations = remap_type_marker_declarations(
            outcome.declarations,
            original_item.source,
        );
        return finish_clip_ownership(
            ParsedCaptureItemOutcome {
                index: outcome.index,
                start: outcome.start,
                end: outcome.end,
                line_start: outcome.line_start,
                line_end: outcome.line_end,
                parsed: outcome.parsed,
                declarations,
                local_destination_marker: outcome.local_destination_marker,
                list: outcome.list,
                fanout: outcome.fanout,
            },
            item,
            &directive_occurrences,
            template,
        );
    }
    if forced_route.is_none()
        && forced_section.is_none()
        && options.recognize_lists
        && !template
        && !note
        && !listen
        && is_bare_at_list_attempt(item)
    {
        return Err(CaptureItemParseError::coded(
            "incomplete_route",
            "`@` is incomplete: type a destination after `@` (for example `@dev`)"
                .to_string(),
        ));
    }
    let parsed = parse_capture_item_masked(
        &masked_item,
        forced_route,
        forced_section,
        options,
        clip,
        note,
        listen,
        target_run,
        &directive_occurrences,
        sase_scan.as_ref(),
    );
    let mut outcome = match parsed {
        Ok(outcome) => {
            // A bare Task route stays literal through resolve, so a header
            // plus only item-wide markers never reaches `missing_text`:
            // catch it on the success path instead.
            if outcome.list.is_none()
                && forced_route.is_none()
                && !parent_is_clip_list_header(item)
                && let Some(marker_error) = list_header_marker_from_resolved(
                    item,
                    &occurrences,
                    &outcome,
                )
            {
                return Err(CaptureItemParseError::coded(
                    "list_header_marker",
                    marker_error,
                ));
            }
            outcome
        }
        Err(error) => {
            if super::type_marker::has_clock_tag_at_item_edge(item)
                && (error.contains(
                    "`^route:block-id` must be the whole capture item",
                ) || error
                    .contains("Pomodoro link capture cannot be combined"))
            {
                return Err(CaptureItemParseError::coded(
                    "clock_tag_on_existing_task",
                    "capture writes clock tags only on new tasks; edit the task line to add #off or #on"
                        .to_string(),
                ));
            }
            if super::type_marker::has_agent_tag_at_item_edge(item)
                && (error.contains(
                    "`^route:block-id` must be the whole capture item",
                ) || error
                    .contains("Pomodoro link capture cannot be combined"))
            {
                return Err(CaptureItemParseError::coded(
                    "agent_tag_on_existing_task",
                    agent_tag_existing_task_error(),
                ));
            }
            if error == missing_text_error()
                && !parent_is_clip_list_header(item)
                && let Some(marker_error) = list_header_marker_from_item(
                    item,
                    &occurrences,
                    forced_route.is_some(),
                )
            {
                return Err(CaptureItemParseError::coded(
                    "list_header_marker",
                    marker_error,
                ));
            }
            if error == missing_text_error()
                && occurrences.iter().any(|item| item.is_marker())
            {
                return Err(type_marker_only_error(&occurrences));
            }
            if error == missing_text_error()
                && directive_occurrences.iter().any(|item| item.is_marker())
            {
                return Err(directive_only_error(
                    &directive_occurrences,
                    options.task_tag_catalog(),
                ));
            }
            if error == super::tokens::INCOMPLETE_SECTION_ERROR {
                return Err(CaptureItemParseError::coded(
                    "incomplete_section",
                    error,
                ));
            }
            if error
                == "add the note text (`Postgres 17 minimum @foo+bar#notes`)"
            {
                return Err(CaptureItemParseError::coded("drawer_text", error));
            }
            if error
                == "`!` takes no drawer: write `@route+id!` without a `#drawer`"
            {
                return Err(CaptureItemParseError::coded(
                    "drawer_toggle",
                    error,
                ));
            }
            if error.starts_with("invalid drawer: use `#slug`") {
                return Err(CaptureItemParseError::coded(
                    "invalid_drawer",
                    error,
                ));
            }
            if let Some(code) = super::drawer_bullet::code_for_message(&error) {
                return Err(CaptureItemParseError::coded(code, error));
            }
            if let Some(code) =
                super::directive::task_tag_code_for_message(&error)
            {
                return Err(CaptureItemParseError::coded(code, error));
            }
            if let Some(code) = super::req_bullets::code_for_message(&error) {
                return Err(CaptureItemParseError::coded(code, error));
            }
            if let Some(code) = super::move_bullet::code_for_message(&error) {
                return Err(CaptureItemParseError::coded(code, error));
            }
            if let Some(code) =
                super::project_relationships::code_for_message(&error)
            {
                return Err(CaptureItemParseError::coded(code, error));
            }
            // An unfinished ` :` / ` ^` names no ID: like the list
            // path, it reports `invalid_project_task_id`. The checkbox
            // copy starts "` :<id>` makes", so the " needs" tail keeps
            // this rule specific to the unfinished shape.
            if (error.starts_with("` :`") || error.starts_with("` ^`"))
                && error.contains(" needs a task ID:")
            {
                return Err(CaptureItemParseError::coded(
                    "invalid_project_task_id",
                    error,
                ));
            }
            if error.starts_with("a new task has no drawers:") {
                return Err(CaptureItemParseError::coded(
                    "invalid_drawer",
                    error,
                ));
            }
            if error.contains("twice on this line; name each task once") {
                return Err(CaptureItemParseError::coded(
                    "duplicate_capture_target",
                    error,
                ));
            }
            if error.contains("are at opposite ends of the line; put every") {
                return Err(CaptureItemParseError::coded(
                    "split_capture_targets",
                    error,
                ));
            }
            // Line-owned `%c` refusals decide their code at the source,
            // matching the editor's sentence exactly (no substring table).
            if error == POMODORO_LINK_CLIP_CONFLICT_ERROR {
                return Err(CaptureItemParseError::coded(
                    "invalid_pomodoro_link",
                    error,
                ));
            }
            if error == EXPLICIT_TOGGLE_ONLY_MARKER_ERROR {
                return Err(CaptureItemParseError::coded(
                    "unsupported_explicit_toggle",
                    error,
                ));
            }
            if error == super::snooze::snooze_existing_clip_error() {
                return Err(CaptureItemParseError::coded(
                    super::snooze::INVALID_SNOOZE_CODE,
                    error,
                ));
            }
            if error == super::directive::directive_not_applicable_error() {
                return Err(CaptureItemParseError::coded(
                    "directive_not_applicable",
                    error,
                ));
            }
            if error == super::sase_block::misplaced_sase_clear_error() {
                return Err(CaptureItemParseError::coded(
                    super::sase_block::MISPLACED_SASE_CLEAR_CODE,
                    error,
                ));
            }
            if error == super::sase_block::existing_task_sase_mix_error() {
                return Err(CaptureItemParseError::coded(
                    super::sase_block::UNSUPPORTED_SASE_BLOCK_CODE,
                    error,
                ));
            }
            // Keep the established parser's diagnostics for malformed
            // underlying forms. Marker-only items are handled above so they
            // never collapse to the generic missing-text copy.
            return Err(CaptureItemParseError::generic(error));
        }
    };

    apply_directives(&directive_occurrences, options.task_tag_catalog())?;
    // Line-owned refusals, including permanent context refusals, run
    // in `finish_clip_ownership`.

    if super::type_marker::is_existing_task_action(&outcome.parsed)
        && super::type_marker::has_clock_tag_at_item_edge(item)
    {
        return Err(CaptureItemParseError::coded(
            "clock_tag_on_existing_task",
            "capture writes clock tags only on new tasks; edit the task line to add #off or #on"
                .to_string(),
        ));
    }
    if super::type_marker::is_existing_task_action(&outcome.parsed)
        && super::type_marker::has_agent_tag_at_item_edge(item)
    {
        return Err(CaptureItemParseError::coded(
            "agent_tag_on_existing_task",
            agent_tag_existing_task_error(),
        ));
    }

    let markers = occurrences
        .iter()
        .filter(|occurrence| occurrence.is_marker())
        .collect::<Vec<_>>();
    if markers.len() > 1 {
        return Err(CaptureItemParseError::coded(
            "duplicate_capture_marker",
            duplicate_marker_error("type marker (#<type>)"),
        ));
    }
    let Some(occurrence) = markers.first() else {
        if let Some(sase_scan) = sase_scan.as_ref() {
            super::sase_block::finalize_strict_sase_block(
                &mut outcome.parsed,
                original_item,
                sase_scan,
                options.forced_task,
                options.forced_drawer,
                options.allow_empty_sase_preload,
            )
            .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
        }
        let declarations = remap_type_marker_declarations(
            outcome.declarations,
            original_item.source,
        );
        return finish_clip_ownership(
            ParsedCaptureItemOutcome {
                index: outcome.index,
                start: outcome.start,
                end: outcome.end,
                line_start: outcome.line_start,
                line_end: outcome.line_end,
                parsed: outcome.parsed,
                declarations,
                local_destination_marker: outcome.local_destination_marker,
                list: outcome.list,
                fanout: outcome.fanout,
            },
            item,
            &directive_occurrences,
            template,
        );
    };
    let marker = match occurrence {
        super::type_marker::TypeMarkerOccurrence::Complete(marker) => {
            marker.clone()
        }
        super::type_marker::TypeMarkerOccurrence::Incomplete { .. } => {
            return Err(CaptureItemParseError::coded(
                "type_marker_needs_task",
                super::type_marker::needs_task_error(None),
            ));
        }
        super::type_marker::TypeMarkerOccurrence::Invalid { raw, .. } => {
            return Err(CaptureItemParseError::coded(
                "invalid_type_marker",
                super::type_marker::invalid_marker_error(raw),
            ));
        }
        super::type_marker::TypeMarkerOccurrence::Escaped { .. } => {
            unreachable!("escaped occurrences are excluded above")
        }
    };
    if outcome.parsed.body.trim().is_empty()
        && super::type_marker::is_new_task(&outcome.parsed)
    {
        return Err(CaptureItemParseError::coded(
            "type_marker_needs_task",
            super::type_marker::needs_task_error(Some(&marker.name)),
        ));
    }
    if !super::type_marker::is_new_task(&outcome.parsed)
        && !super::type_marker::is_existing_type_marker_subject(&outcome.parsed)
    {
        if let Some(sase_scan) = sase_scan.as_ref()
            && sase_scan.is_clear_only()
        {
            return Err(CaptureItemParseError::coded(
                super::sase_block::MISPLACED_SASE_CLEAR_CODE,
                super::sase_block::misplaced_sase_clear_error(),
            ));
        }
        return Err(CaptureItemParseError::coded(
            "type_marker_not_applicable",
            type_marker_not_applicable_error(
                &marker.name,
                &outcome.parsed.kind,
            ),
        ));
    }
    outcome.parsed.type_marker = Some(marker);
    if let Some(sase_scan) = sase_scan.as_ref() {
        super::sase_block::finalize_strict_sase_block(
            &mut outcome.parsed,
            original_item,
            sase_scan,
            options.forced_task,
            options.forced_drawer,
            options.allow_empty_sase_preload,
        )
        .map_err(|(code, msg)| CaptureItemParseError::coded(code, msg))?;
    }
    let declarations = remap_type_marker_declarations(
        outcome.declarations,
        original_item.source,
    );
    finish_clip_ownership(
        ParsedCaptureItemOutcome {
            index: outcome.index,
            start: outcome.start,
            end: outcome.end,
            line_start: outcome.line_start,
            line_end: outcome.line_end,
            parsed: outcome.parsed,
            declarations,
            local_destination_marker: outcome.local_destination_marker,
            list: outcome.list,
            fanout: outcome.fanout,
        },
        item,
        &directive_occurrences,
        template,
    )
}

/// Select an executable target run before the whole-item claims in
/// `parse_capture_item` run. The same line selectors used by the semantic
/// parser supply the run and refusal evidence; an item without a run keeps
/// the original single-item path.
pub(super) fn select_target_run_for_item(
    item: &CaptureItem<'_>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    priority_level_count: Option<u32>,
) -> Result<Option<TargetRunContext>, CaptureItemParseError> {
    if forced_route.is_some() || forced_section.is_some() || item.list.is_some()
    {
        return Ok(None);
    }

    // Match the semantic parser's source-preserving type/directive masks
    // before selecting a route slot.
    let occurrences = super::type_marker::collect_item(item);
    let type_masked_source =
        super::type_marker::masked_source(item, &occurrences);
    let type_masked_item =
        super::type_marker::masked_item(item, &type_masked_source);
    let directive_occurrences =
        super::directive::collect_item(&type_masked_item);
    let masked_source = super::directive::masked_source(
        &type_masked_item,
        &directive_occurrences,
    );
    let mut masked_item =
        super::directive::masked_item(&type_masked_item, &masked_source);
    let marker_only =
        super::type_marker::marker_only_child_lines(item, &occurrences);
    masked_item
        .lines
        .retain(|line| !marker_only.contains(&(line.raw.start, line.raw.end)));
    let Some((parent_line, child_lines)) = masked_item.lines.split_first()
    else {
        return Ok(None);
    };

    let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
    let parent_tokens = super::pomodoro_literal::merge_leading_literal_token(
        &parent_line.raw,
        parent_tokens,
    );
    let (parent_tokens, parent_dependencies) = extract_line_dependencies(
        parent_tokens,
        parent_line.raw.text,
        parent_line.raw.start,
        true,
    );
    let parent_tokens =
        unescape_execution_tokens(parent_tokens, &parent_dependencies.escapes);
    if let Some(result) = try_resolve_parent_target_run(
        parent_tokens.clone(),
        true,
        priority_level_count,
    ) {
        return result.map(|(outcome, selection, terminal_spans)| {
            Some(TargetRunContext {
                line: parent_line.line_number,
                selection,
                terminal_markers: outcome.markers,
                terminal_spans,
            })
        });
    }

    // Child runs can follow a project-note task ID that the established
    // semantic pass strips before marker selection. Resolve the parent's
    // ordinary route and mirror that boundary decision here; if the parent
    // already has an unrelated strict error, let the parser report it.
    let parent_route = resolve_line(parent_tokens, true, true)
        .ok()
        .and_then(|outcome| outcome.route.map(|route| route.token.kind));
    let parent_is_project_note =
        matches!(parent_route, Some(CaptureKind::ProjectNote { .. }));
    // Deeper children count only where the parsers admit them: beneath a
    // requirement chain, exactly like a level-2 child.
    let admitted_children = admitted_child_lines(&masked_item, child_lines);
    let child_seals_note = admitted_children
        .iter()
        .any(|(_, authored)| child_line_seals_project_note(authored.body));
    let parent_takes_ids = parent_is_project_note || child_seals_note;

    for &(line, authored) in &admitted_children {
        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: line.raw.end,
        };
        let tokens = tokenize_line_with_spans(&child_line);
        let (mut tokens, dependencies) = extract_line_dependencies(
            tokens,
            child_line.text,
            child_line.start,
            false,
        );
        if parent_takes_ids {
            let _ = strip_trailing_task_id(&mut tokens);
        }
        let tokens = unescape_execution_tokens(tokens, &dependencies.escapes);
        if let Some(result) =
            try_resolve_child_target_run(tokens, true, priority_level_count)
        {
            return result.map(|(outcome, selection, terminal_spans)| {
                Some(TargetRunContext {
                    line: line.line_number,
                    selection,
                    terminal_markers: outcome.markers,
                    terminal_spans,
                })
            });
        }
    }
    Ok(None)
}

/// Editor target-run probe: the same source-preserving masks and line
/// selectors execution uses, but lexical only. Returns the selected run
/// (when one line holds at least two members, including partial/malformed
/// members) plus any duplicate/split refusal evidence with its exact
/// range. Validation failures never refuse here: each malformed member
/// receives its existing editor needs/diagnostics through per-member
/// parsing. Whole-line child runs fall back to the singleton path, exactly
/// like execution, unless they also refuse.
pub(super) fn find_editor_target_run(
    item: &CaptureItem<'_>,
) -> (
    Option<TargetRunContext>,
    Option<super::target_runs::TargetRefusal>,
) {
    if item.list.is_some() {
        return (None, None);
    }
    let occurrences = super::type_marker::collect_item(item);
    let type_masked_source =
        super::type_marker::masked_source(item, &occurrences);
    let type_masked_item =
        super::type_marker::masked_item(item, &type_masked_source);
    let directive_occurrences =
        super::directive::collect_item(&type_masked_item);
    let masked_source = super::directive::masked_source(
        &type_masked_item,
        &directive_occurrences,
    );
    let mut masked_item =
        super::directive::masked_item(&type_masked_item, &masked_source);
    let marker_only =
        super::type_marker::marker_only_child_lines(item, &occurrences);
    masked_item
        .lines
        .retain(|line| !marker_only.contains(&(line.raw.start, line.raw.end)));
    let Some((parent_line, child_lines)) = masked_item.lines.split_first()
    else {
        return (None, None);
    };

    let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
    let parent_tokens = super::pomodoro_literal::merge_leading_literal_token(
        &parent_line.raw,
        parent_tokens,
    );
    let (parent_tokens, parent_dependencies) = extract_line_dependencies(
        parent_tokens,
        parent_line.raw.text,
        parent_line.raw.start,
        true,
    );
    let parent_tokens =
        unescape_execution_tokens(parent_tokens, &parent_dependencies.escapes);
    if let Some((run, refusal)) = editor_probe_tokens(
        parent_tokens.clone(),
        true,
        parent_line.line_number,
    ) && (run.is_some() || refusal.is_some())
    {
        return (run, refusal);
    }

    let parent_route = resolve_line(parent_tokens, true, true)
        .ok()
        .and_then(|outcome| outcome.route.map(|route| route.token.kind));
    let parent_is_project_note =
        matches!(parent_route, Some(CaptureKind::ProjectNote { .. }));
    // Deeper children count only where the parsers admit them: beneath a
    // requirement chain, exactly like a level-2 child.
    let admitted_children = admitted_child_lines(&masked_item, child_lines);
    let child_seals_note = admitted_children
        .iter()
        .any(|(_, authored)| child_line_seals_project_note(authored.body));
    let parent_takes_ids = parent_is_project_note || child_seals_note;

    for &(line, authored) in &admitted_children {
        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: line.raw.end,
        };
        let tokens = tokenize_line_with_spans(&child_line);
        let (mut tokens, dependencies) = extract_line_dependencies(
            tokens,
            child_line.text,
            child_line.start,
            false,
        );
        if parent_takes_ids {
            let _ = strip_trailing_task_id(&mut tokens);
        }
        let tokens = unescape_execution_tokens(tokens, &dependencies.escapes);
        // Whole-line child runs stay singleton, like execution, unless
        // they refuse.
        if let Some((run, refusal)) =
            editor_probe_tokens(tokens, false, line.line_number)
            && (run.is_some() || refusal.is_some())
        {
            return (run, refusal);
        }
    }
    (None, None)
}

/// Lexical probe for one line's tokens: global declarations leave, terminal
/// markers extract across the run, then the shared refusal/selection
/// helpers decide. Retired priorities defer to the singleton path so the
/// existing diagnostic survives. Single-member selections are not runs.
fn editor_probe_tokens(
    mut tokens: Vec<Token<'_>>,
    leading: bool,
    line_number: usize,
) -> Option<(
    Option<TargetRunContext>,
    Option<super::target_runs::TargetRefusal>,
)> {
    use super::target_runs as runs;
    let _ = take_global_declarations(&mut tokens);
    let (markers, terminal_spans) =
        runs::extract_terminal_markers_crossing_runs(&mut tokens);
    if tokens.is_empty() {
        return Some((None, None));
    }
    let refusal = runs::detect_target_refusals(&tokens, leading, true);
    let has_refusal = !matches!(refusal, runs::TargetRefusal::None);
    let selection = runs::select_target_run(&tokens, leading, true);
    let Some(selection) = selection else {
        if has_refusal {
            return Some((None, Some(refusal)));
        }
        return Some((None, None));
    };
    if selection.members.len() < 2 {
        if has_refusal {
            return Some((None, Some(refusal)));
        }
        return Some((None, None));
    }
    if !leading
        && selection.position == runs::TargetRunPosition::WholeLine
        && !has_refusal
    {
        return Some((None, None));
    }
    // A retired priority extracted from a leading/trailing block belongs
    // to a selected run. For singleton input, leave it to the established
    // editor parser, which may keep a nonterminal `p:N` as literal text.
    let refusal = if has_refusal { Some(refusal) } else { None };
    Some((
        Some(TargetRunContext {
            line: line_number,
            selection,
            terminal_markers: markers,
            terminal_spans,
        }),
        refusal,
    ))
}

/// A route marker plus only item-wide markers on the first line with
/// bullets below: the header must stand alone. Returns the teaching error
/// naming the first stray marker, or `None` when the item is not that
/// shape. Forced destinations keep `@tokens` literal, so they never count.
fn list_header_marker_from_item(
    item: &CaptureItem<'_>,
    occurrences: &[super::type_marker::TypeMarkerOccurrence],
    forced: bool,
) -> Option<String> {
    if forced || item.list.is_some() {
        return None;
    }
    if super::dependencies::scan_item_dependencies(item).has_entries() {
        return None;
    }
    let (parent, children) = item.lines.split_first()?;
    let tokens = tokenize_line_with_spans(&parent.raw);
    let (tokens, _) = extract_line_dependencies(
        tokens,
        parent.raw.text,
        parent.raw.start,
        true,
    );
    let (first, rest) = tokens.split_first()?;
    if parent.raw.text.len() != parent.raw.text.trim_start().len() {
        return None;
    }
    let route = super::tokens::parse_terminal_route_token(first.text)
        .ok()
        .flatten()?;
    if !matches!(route.kind, CaptureKind::Task | CaptureKind::Bullet { .. }) {
        return None;
    }
    // Type markers are masked out of the token stream, so a masked `#fix`
    // reads as a bare route: recover it from the collected occurrences.
    let mut stray: Option<String> = rest
        .split_first()
        .map(|(marker, _)| marker.text.to_string());
    if stray.is_none() {
        stray = occurrences.iter().find_map(|occurrence| {
            if !occurrence.is_marker() {
                return None;
            }
            let span = occurrence.span();
            if span.start < parent.raw.start || span.end > parent.raw.end {
                return None;
            }
            Some(match occurrence {
                super::type_marker::TypeMarkerOccurrence::Complete(marker) => {
                    format!("#{}", marker.name)
                }
                super::type_marker::TypeMarkerOccurrence::Incomplete {
                    ..
                } => "#".to_string(),
                super::type_marker::TypeMarkerOccurrence::Invalid {
                    raw,
                    ..
                } => raw.clone(),
                super::type_marker::TypeMarkerOccurrence::Escaped {
                    ..
                } => return None,
            })
        });
    }
    let stray = stray?;
    if !rest
        .iter()
        .all(|token| is_list_header_marker_token(token.text))
    {
        return None;
    }
    for line in children {
        if let AuthoredLineClass::Item(authored) =
            classify_authored_line(line.raw)
            && authored.depth.is_first()
        {
            if super::clip_placement::is_clip_token(&stray) {
                return Some(
                    super::project_tasks::list_header_clip_marker_error(
                        first.text,
                    ),
                );
            }
            return Some(list_header_marker_error(
                first.text,
                &stray,
                authored.body.trim(),
            ));
        }
    }
    None
}

/// Parse one list bullet block: the bullet's body as a later line (task
/// text plus trailing markers, never a leading-route, operator, URL-ref,
/// caret-link, or picker form) with the header's route filled in. Section
/// bullets parse exactly like `<text> @route#section`.
fn parse_list_bullet_item<'a>(
    item: &CaptureItem<'a>,
    clip: Option<ClipRequest>,
    note: bool,
    listen: bool,
    template: bool,
    options: &CaptureParseOptions<'_>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
    allow_empty_clip_slot: bool,
) -> Result<ParsedCaptureItemOutcome<'a>, CaptureItemParseError> {
    let coded = |code: &'static str, message: String| {
        CaptureItemParseError::coded(code, message)
    };
    let list = item.list.clone().expect("list bullet item");
    let header_text = item
        .source
        .get(list.header_start..list.header_end)
        .unwrap_or("")
        .trim()
        .to_string();
    let file = format!("{}.md", list.route);
    let notes = list.kind == ListKind::Notes;
    if template {
        return Err(coded(
            "template_list",
            super::draft::template_list_error(),
        ));
    }
    if note {
        let suggestion = list_bullet_marker_suggestion("%n", "", &list.route);
        return Err(coded(
            "list_bullet_marker",
            list_bullet_marker_error(&header_text, &file, "%n", &suggestion),
        ));
    }
    if listen {
        let suggestion = list_bullet_marker_suggestion("%l", "", &list.route);
        return Err(coded(
            "list_bullet_marker",
            list_bullet_marker_error(&header_text, &file, "%l", &suggestion),
        ));
    }
    if list.ownerless {
        let Some(line) = item.lines.first() else {
            return Err(CaptureItemParseError::generic(missing_text_error()));
        };
        return Err(match classify_authored_line(line.raw) {
            AuthoredLineClass::Item(authored)
                if authored.depth == AuthoredDepth::NESTED =>
            {
                coded(
                    "orphaned_nested_bullet",
                    orphaned_nested_bullet_error(line.line_number),
                )
            }
            _ => coded(
                "invalid_child_line",
                invalid_child_line_error(line.line_number),
            ),
        });
    }
    if list.count == 0 {
        // A lone `@route` task header with no section is a note pull
        // (§12.20); `@route#section` alone and notes lists keep the
        // existing `empty_list` refusal.
        if !notes && list.section.is_none() {
            let route = list.route.clone();
            return Ok(parsed_capture_item_outcome(
                item,
                ParsedCaptureText {
                    body: String::new(),
                    clip,
                    route: Some(route.clone()),
                    kind: CaptureKind::NotePull { route },
                    scheduled_offset: None,
                    priority_level: None,
                    fresh: None,
                    task_tags: Vec::new(),
                    snooze: None,
                    sub_bullets: Vec::new(),
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    type_marker: None,
                    merge_in: None,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                },
                Vec::new(),
                Some(header_text),
            ));
        }
        return Err(coded("empty_list", empty_list_error(&header_text, notes)));
    }
    let parent_line = item.lines[0];
    let raw_body = item
        .source
        .get(parent_line.raw.start..parent_line.raw.end)
        .unwrap_or("");
    let mut body_text = raw_body.trim().to_string();
    if !notes {
        let (checkbox, rest) = split_leading_checkbox(raw_body.trim_start());
        if let Some(status) = checkbox {
            if status != ' ' {
                return Err(coded(
                    "list_bullet_checkbox",
                    list_bullet_checkbox_error(status),
                ));
            }
            body_text = rest.to_string();
        }
    }
    if body_text.trim_start().starts_with('#') {
        let mut words = body_text.trim_start().split_whitespace();
        let first_word = words.next().unwrap_or("#");
        let rest_words: Vec<&str> = words.collect();
        let example = if rest_words.is_empty() {
            format!("- {first_word}")
        } else {
            format!("- {} {first_word}", rest_words.join(" "))
        };
        return Err(coded(
            "drawer_bullet_position",
            drawer_bullet_position_list_error(notes, &example),
        ));
    }
    // Dependency modifiers leave before marker extraction, exactly like the
    // ordinary path; malformed or partial modifiers refuse here.
    let item_dependencies = scan_item_dependencies(item);
    list_bullet_dependency_errors(&item_dependencies)?;
    let mut parent_tokens = tokenize_line_with_spans(&parent_line.raw);
    let (stripped_tokens, parent_line_dependencies) = extract_line_dependencies(
        parent_tokens,
        parent_line.raw.text,
        parent_line.raw.start,
        true,
    );
    parent_tokens = stripped_tokens;
    let stripped = if notes {
        None
    } else {
        strip_trailing_task_id(&mut parent_tokens)
    };
    if let Some(stripped) = &stripped {
        match &stripped.lex {
            TaskIdLex::Invalid { raw, .. } => {
                return Err(coded(
                    "invalid_project_task_id",
                    invalid_project_task_id_charset_error(raw),
                ));
            }
            TaskIdLex::Valid { id, .. } if is_reserved_project_task_id(id) => {
                return Err(coded(
                    "invalid_project_task_id",
                    reserved_project_task_id_error(id),
                ));
            }
            _ => {}
        }
    }
    refuse_list_bullet_affixes(
        &parent_tokens,
        item.source,
        &header_text,
        &file,
        &list.route,
        body_text.trim(),
    )?;
    let parent_tokens = unescape_execution_tokens(
        parent_tokens,
        &parent_line_dependencies.escapes,
    );
    let mut parent_outcome = resolve_line_with(
        parent_tokens,
        false,
        true,
        options.priority_level_count,
    )
    .map_err(CaptureItemParseError::generic)?;
    apply_task_directives_to_markers(
        &mut parent_outcome.markers,
        directive_occurrences,
        parent_line.raw.start,
        parent_line.raw.end,
        false,
        options.task_tag_catalog(),
    )
    .map_err(CaptureItemParseError::generic)?;
    let mut declarations = global_declarations_from_tokens(
        parent_outcome.declarations,
        parent_line.line_number,
    );
    if parent_outcome.body.is_empty() {
        if stripped.is_some() {
            return Err(coded(
                "invalid_project_task_id",
                empty_project_task_body_error(parent_line.line_number),
            ));
        }
        let parent_has_clip = super::clip_placement::clip_request_in_range(
            directive_occurrences,
            parent_line.raw.start,
            parent_line.raw.end,
        )
        .is_some();
        if !(allow_empty_clip_slot && parent_has_clip) {
            return Err(CaptureItemParseError::generic(missing_text_error()));
        }
    }
    if let Some(marker_text) = parent_outcome
        .route
        .as_ref()
        .map(|route| route.marker_text.clone())
    {
        let suggestion = list_bullet_marker_suggestion(
            &marker_text,
            parent_outcome.body.trim(),
            &list.route,
        );
        return Err(coded(
            "list_bullet_marker",
            list_bullet_marker_error(
                &header_text,
                &file,
                &marker_text,
                &suggestion,
            ),
        ));
    }
    let (stripped_sigil, stripped_id) = match stripped {
        Some(stripped) => match stripped.lex {
            TaskIdLex::Lone { sigil } => {
                return Err(coded(
                    "invalid_project_task_id",
                    unfinished_list_task_id_error(
                        sigil,
                        parent_outcome.body.trim(),
                    ),
                ));
            }
            TaskIdLex::Valid { sigil, id } => (Some(sigil), Some(id)),
            TaskIdLex::Invalid { .. } => {
                unreachable!("invalid list IDs return above")
            }
        },
        None => (None, None),
    };
    let mut aggregate = AggregateMarkers::default();
    aggregate.clip = clip;
    aggregate
        .absorb(parent_outcome.markers, None)
        .map_err(CaptureItemParseError::generic)?;

    let mut sub_bullets = Vec::new();
    let mut sub_bullet_lines = Vec::new();
    let mut sub_bullet_marks = Vec::new();
    // Levels count after the list shift: the bullet is the item line, so
    // only requirement chains nest past its first nested level.
    let mut level_gate = ReqLevelGate::new(REQ_LIST_FREE_LEVELS);
    for line in item.lines.iter().skip(1) {
        let line_number = line.line_number;
        let authored = match classify_authored_line(line.raw) {
            AuthoredLineClass::EmptyOrPlaceholder => {
                refuse_empty_child_task_directives(
                    directive_occurrences,
                    line.raw.start,
                    line.raw.end,
                    line_number,
                    options.task_tag_catalog(),
                )
                .map_err(CaptureItemParseError::generic)?;
                if let Some(depth) =
                    super::clip_placement::placeholder_bullet_depth(
                        line.raw.text,
                    )
                    && let Some(slot) = super::clip_placement::slot_bullet(
                        depth.shallower(),
                        directive_occurrences,
                        line_number,
                        line.raw.start,
                        line.raw.end,
                        sub_bullets.len() + 1,
                    )
                {
                    let mark = leading_checkbox(line.raw.text);
                    level_gate.push(slot.depth.level(), mark.is_some());
                    sub_bullet_lines.push(line_number);
                    sub_bullet_marks.push(mark);
                    sub_bullets.push(slot);
                }
                continue;
            }
            AuthoredLineClass::Item(authored)
                if level_gate.admits(authored.depth.shallower().level()) =>
            {
                authored
            }
            AuthoredLineClass::Invalid
                if !notes && is_deep_placeholder_row(line.raw.text) =>
            {
                continue;
            }
            AuthoredLineClass::Item(_) => {
                return Err(coded(
                    "invalid_child_line",
                    invalid_child_line_message(line_number, !notes),
                ));
            }
            AuthoredLineClass::Invalid => {
                return Err(coded(
                    "invalid_child_line",
                    invalid_child_line_error(line_number),
                ));
            }
        };
        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: line.raw.end,
        };
        let child_tokens = tokenize_line_with_spans(&child_line);
        let (stripped_tokens, child_line_dependencies) =
            extract_line_dependencies(
                child_tokens,
                child_line.text,
                child_line.start,
                false,
            );
        let mut child_tokens = stripped_tokens;
        let child_stripped = if notes {
            None
        } else {
            strip_trailing_task_id(&mut child_tokens)
        };
        // A `^` on a row that says something names that row. Every other
        // token is about the bullet's own task.
        let row_id = child_stripped
            .as_ref()
            .and_then(super::row_ids::row_block_id)
            .filter(|_| {
                let mut words = child_tokens.clone();
                let _ = extract_terminal_markers_with(
                    &mut words,
                    options.priority_level_count,
                );
                words
                    .iter()
                    .any(|token| super::row_ids::has_words(token.text))
            });
        if let Some(child_stripped) =
            child_stripped.as_ref().filter(|_| row_id.is_none())
        {
            match &child_stripped.lex {
                TaskIdLex::Invalid { raw, .. } => {
                    return Err(coded(
                        "invalid_project_task_id",
                        invalid_project_task_id_charset_error(raw),
                    ));
                }
                TaskIdLex::Valid { id, .. }
                    if is_reserved_project_task_id(id) =>
                {
                    return Err(coded(
                        "invalid_project_task_id",
                        reserved_project_task_id_error(id),
                    ));
                }
                TaskIdLex::Valid { .. } => {
                    return Err(coded(
                        "misplaced_project_task_id",
                        misplaced_list_task_id_error(
                            child_stripped.token.text,
                            parent_outcome.body.trim(),
                        ),
                    ));
                }
                TaskIdLex::Lone { sigil } => {
                    return Err(coded(
                        "invalid_project_task_id",
                        unfinished_list_task_id_error(
                            *sigil,
                            parent_outcome.body.trim(),
                        ),
                    ));
                }
            }
        }
        refuse_list_bullet_affixes(
            &child_tokens,
            item.source,
            &header_text,
            &file,
            &list.route,
            parent_outcome.body.trim(),
        )?;
        let child_tokens = unescape_execution_tokens(
            child_tokens,
            &child_line_dependencies.escapes,
        );
        let mut outcome = resolve_line_with(
            child_tokens,
            false,
            true,
            options.priority_level_count,
        )
        .map_err(CaptureItemParseError::generic)?;
        apply_task_directives_to_markers(
            &mut outcome.markers,
            directive_occurrences,
            line.raw.start,
            line.raw.end,
            true,
            options.task_tag_catalog(),
        )
        .map_err(CaptureItemParseError::generic)?;
        declarations.extend(global_declarations_from_tokens(
            outcome.declarations,
            line_number,
        ));
        if outcome.body.is_empty() {
            if child_line_dependencies.stripped_tokens > 0 {
                continue;
            }
            return Err(coded(
                "empty_child_after_markers",
                empty_child_after_markers_error(line_number),
            ));
        }
        if let Some(marker_text) = outcome
            .route
            .as_ref()
            .map(|route| route.marker_text.clone())
        {
            let suggestion = list_bullet_marker_suggestion(
                &marker_text,
                parent_outcome.body.trim(),
                &list.route,
            );
            return Err(coded(
                "list_bullet_marker",
                list_bullet_marker_error(
                    &header_text,
                    &file,
                    &marker_text,
                    &suggestion,
                ),
            ));
        }
        aggregate
            .absorb(outcome.markers, None)
            .map_err(CaptureItemParseError::generic)?;
        let body = outcome.body;
        if body.is_empty() {
            if child_line_dependencies.stripped_tokens > 0 {
                continue;
            }
            return Err(coded(
                "empty_child_after_markers",
                empty_child_after_markers_error(line_number),
            ));
        }
        let mut body = body;
        if let Some(row_id) = &row_id {
            super::row_ids::keep_in_body(&mut body, row_id);
        }
        // The bullet line is this item's text line, so its nested lines sit
        // one level higher than their lexical depth: exactly as `<text>
        // @route` plus those lines as direct children would parse (the
        // equivalence invariant). Deeper lines pass only beneath
        // requirement chains above.
        let depth = authored.depth.shallower();
        let mark = leading_checkbox(authored.body);
        level_gate.push(depth.level(), mark.is_some());
        sub_bullet_lines.push(line_number);
        sub_bullet_marks.push(mark);
        sub_bullets.push(super::clip_placement::with_line_clip(
            AuthoredSubBullet {
                body,
                depth,
                task_id: None,
                move_task: None,
                move_choice: None,
                drawer: None,
                req: None,
                clip: None,
                source: None,
                slot: false,
                relationships: None,
                draft_row: None,
                row_id,
            },
            directive_occurrences,
            line_number,
            line.raw.start,
            line.raw.end,
            sub_bullets.len() + 1,
        ));
    }
    let has_creation_modifiers = aggregate.clip.is_some()
        || aggregate.scheduled_offset.is_some()
        || aggregate.priority_level.is_some()
        || aggregate.snooze.is_some()
        || aggregate.fresh.is_some()
        || !aggregate.task_tags.is_empty();
    let (parent_body, note_block_id) = if notes {
        super::notebook::strip_trailing_caret_id(&parent_outcome.body)
    } else {
        (parent_outcome.body.clone(), None)
    };
    let (route, kind) = match (notes, stripped_id) {
        (true, _) => (
            Some(list.route.clone()),
            CaptureKind::Bullet {
                section_prefix: list.section.clone(),
                exact: list.exact,
                block_id: note_block_id,
            },
        ),
        (false, Some(id)) if stripped_sigil == Some(':') => (
            Some(list.route.clone()),
            CaptureKind::Pomodoro {
                block_id: id,
                pomodoro_name: None,
                pomodoro_name_is_literal: false,
                start: None,
                close: None,
            },
        ),
        (false, Some(id)) => (
            Some(list.route.clone()),
            CaptureKind::TaskWithBlockId { block_id: id },
        ),
        (false, None) => (Some(list.route.clone()), CaptureKind::Task),
    };
    super::drawer_bullet::finish_execution_drawer_bullets(
        &kind,
        &parent_body,
        &mut sub_bullets,
    )
    .map_err(CaptureItemParseError::generic)?;
    super::req_bullets::apply_to_execution(
        ReqHost::from_kind(&kind, &parent_body),
        &parent_body,
        REQ_LIST_FREE_LEVELS,
        &mut sub_bullets,
        &sub_bullet_lines,
        &sub_bullet_marks,
    )
    .map_err(|refusal| coded(refusal.code, refusal.message))?;
    let (dependencies, dependency_target) = execution_item_dependencies(
        &item_dependencies,
        &kind,
        route.as_deref(),
        parent_body.is_empty(),
        has_creation_modifiers,
        Some(&header_text),
    )
    .map_err(CaptureItemParseError::generic)?;
    // List captures never snooze: a list fans one header out to many tasks
    // and a single `%z` cannot name which one it snoozes.
    if let Some(snooze) = aggregate.snooze.as_ref() {
        if snooze.is_bare() {
            return Err(super::snooze::incomplete_snooze_error("%z").into());
        }
        return Err(super::snooze::snooze_unsupported_kind_error(
            "a list capture takes no `%z`; give the snoozed task its own item",
        )
        .into());
    }
    Ok(parsed_capture_item_outcome(
        item,
        ParsedCaptureText {
            body: parent_body,
            clip: aggregate.clip,
            route,
            kind,
            scheduled_offset: aggregate.scheduled_offset,
            priority_level: aggregate.priority_level,
            snooze: aggregate.snooze.clone(),
            fresh: aggregate.fresh.clone(),
            task_tags: aggregate.task_tags.clone(),
            sub_bullets,
            dependencies,
            blocked_tasks: execution_blocked_tasks(&item_dependencies),
            relations: execution_relations(&item_dependencies),
            dependency_target,
            type_marker: None,
            merge_in: None,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        },
        declarations,
        Some(header_text),
    ))
}

/// Refuse malformed or partial dependency modifiers on a list bullet before
/// any other list rule, mirroring the ordinary item's dependency gate.
fn list_bullet_dependency_errors(
    found: &ItemDependencySet,
) -> Result<(), CaptureItemParseError> {
    let invalid = [
        found
            .invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
        found
            .blocked_invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
        found
            .relation_invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|(start, _)| *start)
    .map(|(_, message)| message);
    if let Some(invalid) = invalid {
        return Err(CaptureItemParseError::generic(invalid));
    }
    if found.has_partial_tokens() {
        let mut partials: Vec<(usize, String)> = Vec::new();
        if let Some(partial) = found.partials.first() {
            partials.push((partial.0, incomplete_dependency_error()));
        }
        if let Some(partial) = found.blocked_partials.first() {
            partials.push((partial.0, incomplete_blocked_task_error()));
        }
        if let Some(partial) = found.relation_target_partials.first() {
            partials.push((partial.0, incomplete_relation_target_error()));
        }
        if let Some(partial) = found.relation_label_partials.first() {
            partials.push((partial.0, incomplete_relation_label_error()));
        }
        partials.sort_by_key(|(start, _)| *start);
        if let Some((_, message)) = partials.first() {
            return Err(CaptureItemParseError::generic(message.clone()));
        }
    }
    Ok(())
}

/// Refuse affixes that would route a list bullet elsewhere: a trailing
/// parent selector (`+`/`+query`) or a task completion (`!note:id`).
fn refuse_list_bullet_affixes(
    tokens: &[Token<'_>],
    source: &str,
    header: &str,
    file: &str,
    route: &str,
    body: &str,
) -> Result<(), CaptureItemParseError> {
    for token in tokens {
        if crate::native::capture_links::is_protected_markup_range(
            source,
            token.start,
            token.end,
        ) {
            continue;
        }
        if token.text.starts_with('!')
            && token.text.contains(':')
            && !token.text.starts_with("!!")
            && !token.text.starts_with("![")
        {
            let suggestion =
                list_bullet_marker_suggestion(token.text, body, route);
            return Err(CaptureItemParseError::coded(
                "list_bullet_marker",
                list_bullet_marker_error(header, file, token.text, &suggestion),
            ));
        }
    }
    if let Some(token) = tokens.last()
        && let Some(query) = token.text.strip_prefix('+')
        && !query.starts_with('+')
        && !query.starts_with('-')
        && !query
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit())
        && !crate::native::capture_links::is_protected_markup_range(
            source,
            token.start,
            token.end,
        )
    {
        let suggestion = list_bullet_marker_suggestion(token.text, body, route);
        return Err(CaptureItemParseError::coded(
            "list_bullet_marker",
            list_bullet_marker_error(header, file, token.text, &suggestion),
        ));
    }
    Ok(())
}

/// A resolved bare-Task header with only item-wide markers and bullets
/// below: the header must stand alone. The bare `@route` form stays literal
/// through resolve, so this runs on the success path; the `missing_text`
/// path (sealed `@route#section` markers) is handled separately.
fn list_header_marker_from_resolved(
    item: &CaptureItem<'_>,
    occurrences: &[super::type_marker::TypeMarkerOccurrence],
    outcome: &ParsedCaptureItemOutcome<'_>,
) -> Option<String> {
    if outcome.parsed.route.is_some() {
        return None;
    }
    if super::dependencies::scan_item_dependencies(item).has_entries() {
        return None;
    }
    if !outcome
        .parsed
        .sub_bullets
        .iter()
        .any(|sub| sub.depth.is_first())
    {
        return None;
    }
    let (parent, _) = item.lines.split_first()?;
    let body = outcome.parsed.body.trim();
    if body.is_empty() {
        return None;
    }
    let mut tokens = parent.raw.text.split_whitespace();
    let first = tokens.next()?;
    if body != first {
        return None;
    }
    let route = super::tokens::parse_terminal_route_token(first)
        .ok()
        .flatten()?;
    if !matches!(route.kind, CaptureKind::Task | CaptureKind::Bullet { .. }) {
        return None;
    }
    let mut rest = tokens.peekable();
    let stray = if let Some(marker) = rest.next() {
        if !is_list_header_marker_token(marker) {
            return None;
        }
        marker.to_string()
    } else {
        occurrences
            .iter()
            .filter(|occurrence| {
                occurrence.is_marker()
                    && occurrence.span().start >= parent.raw.start
                    && occurrence.span().end <= parent.raw.end
            })
            .find_map(|occurrence| match occurrence {
                super::type_marker::TypeMarkerOccurrence::Complete(marker) => {
                    Some(format!("#{}", marker.name))
                }
                super::type_marker::TypeMarkerOccurrence::Incomplete {
                    ..
                } => Some("#".to_string()),
                super::type_marker::TypeMarkerOccurrence::Invalid {
                    raw,
                    ..
                } => Some(raw.clone()),
                super::type_marker::TypeMarkerOccurrence::Escaped {
                    ..
                } => None,
            })?
    };
    for marker in rest {
        if !is_list_header_marker_token(marker) {
            return None;
        }
    }
    let bullet = outcome
        .parsed
        .sub_bullets
        .iter()
        .find(|sub| sub.depth.is_first())
        .map(|sub| sub.body.trim())?;
    if super::clip_placement::is_clip_token(&stray) {
        return Some(super::project_tasks::list_header_clip_marker_error(
            first,
        ));
    }
    Some(list_header_marker_error(first, &stray, bullet))
}

/// A bare `@` header with list bullets below: the route was never
/// finished, so the draft needs a route instead of filing literally.
/// Column-zero is required; indented lines keep their literal meaning,
/// and forced/template modes bypass this refusal.
fn is_bare_at_list_attempt(item: &CaptureItem<'_>) -> bool {
    let Some((first, rest)) = item.lines.split_first() else {
        return false;
    };
    if first.raw.text.len() != first.raw.text.trim_start().len() {
        return false;
    }
    if first.raw.text.trim() != "@" {
        return false;
    }
    rest.iter().any(|line| {
        matches!(
            super::draft::classify_authored_line(line.raw),
            super::draft::AuthoredLineClass::Item(authored)
                if authored.depth.is_first()
        )
    })
}

/// Whether a token may follow a list header on its own line: schedule,
/// priority, `%` directives, and `#` type markers. Anything else (prose,
/// routes, selectors, completions) keeps the ordinary reading.
fn is_list_header_marker_token(token: &str) -> bool {
    super::markers::parse_schedule_token(token).is_some()
        || super::markers::parse_priority_token(token).is_some()
        || super::markers::parse_retired_priority_token(token).is_some()
        || token.starts_with('%')
        || token.starts_with('#')
}

fn remap_type_marker_declarations<'a>(
    declarations: Vec<GlobalDeclarationToken<'_>>,
    source: &'a str,
) -> Vec<GlobalDeclarationToken<'a>> {
    declarations
        .into_iter()
        .filter_map(|declaration| {
            let start = declaration.token.start;
            let end = declaration.token.end;
            Some(GlobalDeclarationToken {
                token: Token {
                    text: source.get(start..end)?,
                    start,
                    end,
                },
                line_number: declaration.line_number,
            })
        })
        .collect()
}

fn apply_directives(
    occurrences: &[super::directive::DirectiveOccurrence],
    tag_catalog: &TaskTagCatalog,
) -> Result<(), CaptureItemParseError> {
    let resolved = super::directive::resolve_item_scoped(occurrences);
    match resolved {
        Ok(directives) => {
            // Template drafts are framed before items are parsed, so a
            // `%t` that reaches an item is not on the draft's first item
            // (or came from a row value).
            if directives.template {
                return Err(CaptureItemParseError::coded(
                    "template_directive_misplaced",
                    super::directive::template_directive_misplaced_error(),
                ));
            }
            Ok(())
        }
        Err(error) => Err(item_scoped_error(occurrences, error, tag_catalog)),
    }
}

/// An item-scoped directive refusal, with an unclaimed `%<word>` that names
/// a catalog tag taught as its `%o:<tag>` directive.
fn item_scoped_error(
    occurrences: &[super::directive::DirectiveOccurrence],
    (message, code, span): (String, &'static str, std::ops::Range<usize>),
    tag_catalog: &TaskTagCatalog,
) -> CaptureItemParseError {
    let message = super::directive::taught_unknown_directive(
        occurrences,
        &span,
        tag_catalog,
    )
    .map_or(message, |(taught, _)| taught);
    CaptureItemParseError::coded(code, message)
}

pub(crate) fn parent_is_clip_list_header(item: &CaptureItem<'_>) -> bool {
    if item.list.is_some() {
        return false;
    }
    let Some((parent, children)) = item.lines.split_first() else {
        return false;
    };
    if !children.iter().any(|line| {
        matches!(
            classify_authored_line(line.raw),
            AuthoredLineClass::Item(authored) if authored.depth.is_first()
        )
    }) {
        return false;
    }
    let tokens = tokenize_line_with_spans(&parent.raw);
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    let Some(route) = super::tokens::parse_terminal_route_token(first.text)
        .ok()
        .flatten()
    else {
        return false;
    };
    if !matches!(route.kind, CaptureKind::Task | CaptureKind::Bullet { .. }) {
        return false;
    }
    !rest.is_empty()
        && rest
            .iter()
            .all(|token| super::clip_placement::is_clip_token(token.text))
}

fn finish_clip_ownership<'a>(
    mut outcome: ParsedCaptureItemOutcome<'a>,
    item: &CaptureItem<'_>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
    is_template: bool,
) -> Result<ParsedCaptureItemOutcome<'a>, CaptureItemParseError> {
    for line in &item.lines {
        super::directive::refuse_same_line_clip_duplicate(
            directive_occurrences,
            line.raw.start,
            line.raw.end,
        )
        .map_err(|(message, code, _)| {
            CaptureItemParseError::coded(code, message)
        })?;
    }
    let parent = item.lines.first();
    let parent_clip = parent
        .and_then(|line| {
            super::clip_placement::clip_request_in_range(
                directive_occurrences,
                line.raw.start,
                line.raw.end,
            )
        })
        .or_else(|| outcome.parsed.clip.clone());
    let (line, start, end, raw) = parent
        .map(|line| {
            (
                line.line_number,
                line.raw.start,
                line.raw.end,
                line.raw.text,
            )
        })
        .unwrap_or((1, 0, 0, ""));
    apply_parent_close_clip(
        &mut outcome.parsed,
        parent_clip.clone(),
        line,
        start,
        end,
        raw,
    )
    .map_err(|message| {
        CaptureItemParseError::coded("invalid_pomodoro_close", message)
    })?;
    super::clip_placement::finish_line_owned_clips(
        &mut outcome.parsed,
        line,
        start,
        end,
        raw,
        parent_clip,
        parent_is_clip_list_header(item),
        is_template,
    )
    .map_err(|refusal| {
        CaptureItemParseError::coded(refusal.code, refusal.message)
    })?;
    Ok(outcome)
}

fn apply_parent_close_clip(
    parsed: &mut ParsedCaptureText,
    parent_clip: Option<ClipRequest>,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_raw: &str,
) -> Result<(), String> {
    let Some(clip) = parent_clip.clone() else {
        return Ok(());
    };
    let (spec, all_link_tail) = match &mut parsed.kind {
        CaptureKind::PomodoroClose { spec } => (spec, false),
        CaptureKind::PomodoroPast { spec } => {
            let tail = !spec.links.is_empty();
            (&mut spec.close, tail)
        }
        _ => return Ok(()),
    };
    if all_link_tail {
        return Ok(());
    }
    let default_index = default_log_index_with_all(
        spec.in_progress.as_deref(),
        &spec.park,
        &spec.complete,
        &spec.drop,
        spec.park_all,
        spec.complete_all,
    );
    let needs_slot = spec.log.iter().all(|entry| {
        !matches!(
            entry.origin,
            CloseLogOrigin::Inline { .. } | CloseLogOrigin::InlineStar { .. }
        )
    });
    if needs_slot && default_index.is_none() {
        let (listed, completed) = not_worked_suggestions(
            1,
            spec.in_progress.as_deref(),
            &spec.park,
            &spec.complete,
            &spec.drop,
        );
        return Err(close_inline_no_default_error(
            &spec.raw, &listed, &completed,
        ));
    }
    attach_inline_close_clip(
        &mut spec.log,
        Some(clip),
        parent_line,
        parent_start,
        parent_end,
        parent_raw,
        &spec.raw,
        default_index,
    );
    Ok(())
}

fn directive_only_error(
    occurrences: &[super::directive::DirectiveOccurrence],
    tag_catalog: &TaskTagCatalog,
) -> CaptureItemParseError {
    match super::directive::resolve_item_scoped(occurrences) {
        Err(error) => item_scoped_error(occurrences, error, tag_catalog),
        Ok(directives) if directives.clip.is_some() => {
            CaptureItemParseError::generic(missing_text_error())
        }
        Ok(_) => CaptureItemParseError::generic(missing_text_error()),
    }
}

fn type_marker_only_error(
    occurrences: &[super::type_marker::TypeMarkerOccurrence],
) -> CaptureItemParseError {
    let markers = occurrences
        .iter()
        .filter(|occurrence| occurrence.is_marker())
        .collect::<Vec<_>>();
    if markers.len() > 1 {
        return CaptureItemParseError::coded(
            "duplicate_capture_marker",
            duplicate_marker_error("type marker (#<type>)"),
        );
    }
    match markers.first().copied() {
        Some(super::type_marker::TypeMarkerOccurrence::Complete(marker)) => {
            CaptureItemParseError::coded(
                "type_marker_needs_task",
                super::type_marker::needs_task_error(Some(&marker.name)),
            )
        }
        Some(super::type_marker::TypeMarkerOccurrence::Incomplete {
            ..
        }) => CaptureItemParseError::coded(
            "type_marker_needs_task",
            super::type_marker::needs_task_error(None),
        ),
        Some(super::type_marker::TypeMarkerOccurrence::Invalid {
            raw, ..
        }) => CaptureItemParseError::coded(
            "invalid_type_marker",
            super::type_marker::invalid_marker_error(raw),
        ),
        _ => CaptureItemParseError::generic(missing_text_error()),
    }
}

fn type_marker_not_applicable_error(name: &str, kind: &CaptureKind) -> String {
    super::type_marker::type_marker_not_applicable_error(
        name,
        super::type_marker::refusal_subject_for_kind(kind),
    )
}

/// One accepted move-bullet post-pass outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ExecutionMoveOutcome {
    Move(MoveBullet),
    Choice(MoveChoiceBullet),
}

/// Interpret one move-bullet lexer hit in the project-note post-pass, in
/// source order. Returns the recorded move or choice on success and the
/// refusal message otherwise. The caller clears the bullet body and records
/// the outcome.
#[allow(clippy::too_many_arguments)]
fn interpret_execution_move(
    hit: MoveBulletHit,
    pass: &mut ProjectTaskPass,
    sub_bullets: &[AuthoredSubBullet],
    index: usize,
    line_number: usize,
    route: &str,
    new_id: &str,
) -> Result<ExecutionMoveOutcome, String> {
    let invalid = |kind: &MoveBulletInvalid| -> String {
        match kind {
            MoveBulletInvalid::Text { sigil, id } => {
                super::move_bullet::move_bullet_text_error(*sigil, id, route)
            }
            MoveBulletInvalid::Marker { token } => {
                super::move_bullet::move_bullet_marker_error(token)
            }
            MoveBulletInvalid::Checkbox { status } => {
                super::move_bullet::move_bullet_checkbox_error(*status)
            }
            MoveBulletInvalid::CrossNote { sigil, id } => {
                super::move_bullet::move_bullet_cross_note_error(
                    *sigil, id, route,
                )
            }
            MoveBulletInvalid::Reserved { sigil, id } => {
                super::move_bullet::move_bullet_reserved_error(
                    *sigil, id, route,
                )
            }
            MoveBulletInvalid::BadId { raw } => {
                invalid_project_task_id_charset_error(raw)
            }
            MoveBulletInvalid::ChoiceText => {
                super::move_bullet::move_choice_text_error(route)
            }
            MoveBulletInvalid::ChoiceColon => {
                super::move_bullet::move_choice_colon_error()
            }
        }
    };
    match hit {
        MoveBulletHit::Invalid { kind, .. } => Err(invalid(&kind)),
        MoveBulletHit::Choice { span } => {
            if sub_bullets
                .get(index + 1)
                .is_some_and(|next| next.depth.is_nested())
            {
                return Err(super::move_bullet::move_choice_nested_error());
            }
            if let Some(first) = pass.register_choice(line_number) {
                return Err(super::move_bullet::move_choice_duplicate_error(
                    first,
                ));
            }
            Ok(ExecutionMoveOutcome::Choice(MoveChoiceBullet {
                range: (span.start, span.end),
            }))
        }
        MoveBulletHit::Unfinished { sigil, .. } => Err(
            super::move_bullet::move_bullet_unfinished_error(sigil, route),
        ),
        MoveBulletHit::Complete {
            sigil,
            id,
            sigil_span,
            id_span,
            ..
        } => {
            if sub_bullets
                .get(index + 1)
                .is_some_and(|next| next.depth.is_nested())
            {
                let basename =
                    crate::native::capture_project_note::project_note_basename(
                        route, new_id,
                    );
                let stem = basename.strip_suffix(".md").unwrap_or(&basename);
                return Err(super::move_bullet::move_bullet_nested_error(
                    stem, &id,
                ));
            }
            match pass.register_move(sigil, &id, line_number) {
                MoveIdOutcome::Accept => {
                    Ok(ExecutionMoveOutcome::Move(MoveBullet {
                        sigil,
                        block_id: Some(id),
                        range: (sigil_span.0, id_span.1),
                        via: super::model::MoveVia::Bullet,
                        minted: false,
                    }))
                }
                MoveIdOutcome::Duplicate { first_line } => {
                    Err(super::move_bullet::move_bullet_duplicate_error(
                        sigil, &id, first_line,
                    ))
                }
                MoveIdOutcome::Collision { authored_line } => {
                    Err(super::move_bullet::move_bullet_id_collision_error(
                        &id,
                        route,
                        line_number,
                        authored_line,
                    ))
                }
            }
        }
    }
}

/// The child lines of `item` its parsers admit, each with its authored
/// line: levels within two always, deeper ones only beneath a requirement
/// chain. `child_lines` is `item.lines[1..]`.
fn admitted_child_lines<'i, 'a>(
    item: &CaptureItem<'a>,
    child_lines: &'i [ItemLine<'a>],
) -> Vec<(&'i ItemLine<'a>, AuthoredLine<'a>)> {
    child_lines
        .iter()
        .zip(
            super::req_bullets::admitted_authored_lines(item)
                .into_iter()
                .skip(1),
        )
        .filter_map(|(line, admitted)| {
            admitted.map(|admitted| (line, admitted.authored))
        })
        .collect()
}

/// Item-level narrow snooze-drop claim: a single-line item whose whole
/// parent line is exactly `@<route>:<block-id>!`. Returns the lower-cased
/// route, block ID, full-marker absolute span, and marker text. No authored
/// children, dependency modifiers, or second tokens can hide behind a
/// single whitespace-free token, so a claim here is always marker-only.
pub(super) fn parse_snooze_drop_item(
    item: &CaptureItem<'_>,
) -> Option<(String, String, (usize, usize), String)> {
    if item.lines.len() != 1 {
        return None;
    }
    let parent = item.lines.first()?;
    let trimmed = parent.raw.text.trim();
    let drop = super::snooze::parse_snooze_drop_token(trimmed)?;
    let offset = parent.raw.text.find(trimmed)?;
    let start = parent.raw.start + offset;
    Some((
        drop.route,
        drop.block_id,
        (start, start + trimmed.len()),
        trimmed.to_string(),
    ))
}

/// Human detail for a `%z` on an item kind with no snoozable task target.
fn snooze_unsupported_kind_detail(kind: &CaptureKind) -> &'static str {
    match kind {
        CaptureKind::SubBullet { .. } => {
            "a `@route+id` sub-bullet capture takes no `%z`"
        }
        CaptureKind::Bullet { .. } => {
            "a `@route#section` bullet capture takes no `%z`"
        }
        CaptureKind::ProjectNote { .. } => {
            "a project-note capture takes no `%z`"
        }
        CaptureKind::PomodoroNote => {
            "a `%n` Pomodoro-note capture takes no `%z`"
        }
        CaptureKind::Ref(_) => "a reference capture takes no `%z`",
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. } => {
            "a record capture takes no `%z`"
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. } => {
            "a notebook capture takes no `%z`"
        }
        CaptureKind::NotePull { .. } => "a note-pull capture takes no `%z`",
        CaptureKind::TaskComplete { .. } => "a task completion takes no `%z`",
        _ => "this capture form takes no `%z`",
    }
}

fn task_complete_outcome<'a>(
    item: &CaptureItem<'a>,
    dependency: &super::dependencies::DependencyRef,
    answer: Option<super::question_answer::QuestionAnswer>,
) -> ParsedCaptureItemOutcome<'a> {
    parsed_capture_item_outcome(
        item,
        ParsedCaptureText {
            body: String::new(),
            clip: None,
            route: None,
            kind: CaptureKind::TaskComplete {
                raw: dependency.raw.clone(),
                note: dependency.note.clone(),
                block_id: dependency.block_id.clone(),
                quoted: dependency.quoted,
                answer: answer.map(Box::new),
            },
            scheduled_offset: None,
            priority_level: None,
            fresh: None,
            task_tags: Vec::new(),
            snooze: None,
            sub_bullets: Vec::new(),
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            type_marker: None,
            merge_in: None,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        },
        Vec::new(),
        Some(dependency.raw.clone()),
    )
}

/// Claim a question item with answer bullets. It comes before transfers and
/// masking, like a record, because the bullets are plain text. `None` for
/// every other item, whose bullets the ordinary parser refuses.
pub(super) fn claim_question_answer<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Option<ParsedCaptureItemOutcome<'a>>, CaptureItemParseError> {
    if forced_route.is_some()
        || forced_section.is_some()
        || options.explicit_destination
    {
        return Ok(None);
    }
    let Some(claim) =
        super::question_answer::claim(item, options.question_policy)
    else {
        return Ok(None);
    };
    match claim.problems.into_iter().next() {
        Some(problem) => Err(CaptureItemParseError::coded_at(
            super::question_answer::INVALID_QUESTION_ANSWER,
            problem.message,
            Some(problem.range),
        )),
        None => Ok(Some(task_complete_outcome(
            item,
            &claim.dependency,
            Some(claim.answer),
        ))),
    }
}

fn parse_capture_item_masked<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
    clip: Option<ClipRequest>,
    note: bool,
    listen: bool,
    target_run: Option<&TargetRunContext>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
    sase_scan: Option<&super::sase_block::CollectedSaseItem>,
) -> Result<ParsedCaptureItemOutcome<'a>, String> {
    let Some((parent_line, child_lines)) = item.lines.split_first() else {
        return Err(missing_text_error());
    };
    let detect_route = forced_route.is_none();
    let mut declarations = Vec::new();

    let parent_normalized = normalize_task_text(parent_line.raw.text);
    // Bodyless `%n %c` writes its clip lines directly with no wrapper; the
    // masked parent is empty but the line-owned clip keeps it a Pomodoro
    // note (phase clip-projects).
    let bodyless_pomodoro_clip = note && clip.is_some();
    if parent_normalized.is_empty() && !bodyless_pomodoro_clip {
        return Err(missing_text_error());
    }
    // A whole-item `!` token is claimed before dependency scanning, so
    // a claimed item gets the `!` teaching error rather than a
    // dependency error, matching the editor: queries and padded items
    // fail with teaching errors, and complete tokens become
    // `TaskComplete`. `@@` inheritance skips these items: the kind below
    // is never `Task`, so draft resolution leaves the global declaration
    // alone.
    if let Some(claim) = claim_bang_item(item) {
        match claim {
            BangClaim::Query { raw, .. } => {
                return Err(bang_picker_error(&raw));
            }
            BangClaim::Invalid(invalid) => {
                return Err(invalid.message);
            }
            BangClaim::Complete(dependency) => {
                if forced_route.is_some() || forced_section.is_some() {
                    return Err(bang_invalid_error(
                        &dependency.raw,
                        "its forced destination flags",
                    ));
                }
                if let Some(occurrence) =
                    super::directive::first_task_occurrence_on_line(
                        directive_occurrences,
                        parent_line.raw.start,
                        parent_line.raw.end,
                    )
                {
                    return Err(bang_invalid_error(
                        &dependency.raw,
                        &format!(
                            "`{}`",
                            super::directive::display_token(occurrence)
                        ),
                    ));
                }
                return Ok(task_complete_outcome(item, &dependency, None));
            }
        }
    }
    // A whole-draft `@route^id` caret Go To is never executable: it
    // rejects with the T5 teaching error before the `&` dependency scan.
    // Forced flags do not change this. The refusal is lexical and never
    // reads the vault; notebook wording uses the already-loaded policy
    // when it is present.
    if let Some(claimed) = caret_goto_token(item) {
        let notebook = options.notebook_policy.is_some_and(|policy| {
            !matches!(
                policy.lookup(claimed.route, item.start),
                super::notebook::NotebookRouteLookup::Miss
            )
        });
        return Err(caret_goto_error(
            claimed.token.text,
            &crate::native::capture::route_label(
                &claimed.route.to_ascii_lowercase(),
            ),
            claimed.block_id,
            notebook,
        ));
    }
    // `&note:block-id` prerequisites and `*note:block-id` blocked tasks
    // are staged for the writer:
    // malformed or half-typed modifiers fail here, operator items fail
    // with a targeted diagnostic, and complete modifiers strip from the
    // marker runs below so the established pipeline resolves the
    // remaining tokens unchanged. Ownership is decided once the finished
    // item kind is known; ownerless items retry after `@@` inheritance in
    // draft resolution.
    let (item_dependencies, relationship_lines) =
        scan_item_relationship_lines(item);
    let invalid = [
        item_dependencies
            .invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
        item_dependencies
            .blocked_invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
        item_dependencies
            .relation_invalid
            .first()
            .map(|invalid| (invalid.start, invalid.message.clone())),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|(start, _)| *start)
    .map(|(_, message)| message);
    if let Some(invalid) = invalid {
        return Err(invalid);
    }
    if item_dependencies.has_partial_tokens() {
        let mut partials: Vec<(usize, String)> = Vec::new();
        if let Some(partial) = item_dependencies.partials.first() {
            partials.push((partial.0, incomplete_dependency_error()));
        }
        if let Some(partial) = item_dependencies.blocked_partials.first() {
            partials.push((partial.0, incomplete_blocked_task_error()));
        }
        if let Some(partial) =
            item_dependencies.relation_target_partials.first()
        {
            partials.push((partial.0, incomplete_relation_target_error()));
        }
        if let Some(partial) = item_dependencies.relation_label_partials.first()
        {
            partials.push((partial.0, incomplete_relation_label_error()));
        }
        partials.sort_by_key(|(start, _)| *start);
        if let Some((_, message)) = partials.first() {
            return Err(message.clone());
        }
    }
    let has_dependencies = item_dependencies.has_entries();
    let relationship_sigil = item_dependencies.sigil();
    if has_dependencies {
        reject_operator_dependencies(
            item,
            parent_line,
            forced_route,
            forced_section,
            relationship_sigil,
        )?;
    }
    // A `:` picker query is never executable: it rejects with a teaching
    // error before any other item parser, so the whole batch rolls back.
    // Forced flags do not change this.
    if let Some(token) = task_link_query_token(item) {
        let query = token.text.strip_prefix(':').unwrap_or_default();
        if parse_caret_link_token(&format!("^{query}")).is_ok() {
            return Err(task_link_picker_at_error(token.text, query));
        }
        return Err(task_link_picker_error(token.text));
    }
    if let Some(message) = early_link_operator_body_error(parent_line) {
        return Err(message);
    }
    // A narrow `@route:id!` item drops that task's active snooze row. It is
    // claimed before ordinary target validation so the trailing `!` never
    // reaches block-ID validation, which stays as strict as before. The
    // `!` here is not the `@route+id!` toggle: it never completes, wakes,
    // or cancels the task itself.
    if forced_route.is_none()
        && forced_section.is_none()
        && !options.explicit_destination
        && !directive_occurrences
            .iter()
            .any(super::directive::is_task_occurrence)
        && let Some(drop) = parse_snooze_drop_item(item)
    {
        let (drop_route, drop_block_id, drop_span, marker_text) = drop;
        let link_kind = CaptureKind::PomodoroLink {
            block_id: drop_block_id.clone(),
            pomodoro_name: None,
            pomodoro_name_is_literal: false,
            start: None,
            close: None,
            spelling: PomodoroLinkSpelling::At,
        };
        let (dependencies, dependency_target) = execution_item_dependencies(
            &item_dependencies,
            &link_kind,
            Some(&drop_route),
            true,
            false,
            Some(&marker_text),
        )?;
        return Ok(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: String::new(),
                clip: None,
                route: Some(drop_route),
                kind: link_kind,
                scheduled_offset: None,
                priority_level: None,
                fresh: None,
                task_tags: Vec::new(),
                snooze: Some(super::snooze::SnoozeIntent::drop(Some(
                    drop_span,
                ))),
                sub_bullets: Vec::new(),
                dependencies,
                blocked_tasks: execution_blocked_tasks(&item_dependencies),
                relations: execution_relations(&item_dependencies),
                dependency_target,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            Vec::new(),
            Some(marker_text),
        ));
    }
    if let Some(outcome) = parse_pomodoro_equals_item(
        item,
        parent_line,
        forced_route,
        forced_section,
        directive_occurrences,
    )? {
        return Ok(outcome);
    }
    // The lone whole-item `+` remains its existing five-minute adjustment.
    // Every other eligible bare-plus selector requires an explicit task
    // choice before capture, so it cannot fall through as inbox prose.
    if let Some(selector) = parent_task_selector_tokens(item)
        .into_iter()
        .find(|selector| !selector.dual_use_adjustment)
    {
        return Err(if has_dependencies {
            parent_task_relate_error(selector.token.text)
        } else {
            parent_task_picker_error(selector.token.text)
        });
    }
    refuse_adjust_task_directive_extras(
        item,
        parent_line,
        directive_occurrences,
    )?;
    if let Some(outcome) = parse_pomodoro_adjust_item(
        item,
        parent_line,
        forced_route,
        forced_section,
    )? {
        return Ok(outcome);
    }
    {
        let mut extra_markers = TerminalMarkers::default();
        apply_task_directives_to_markers(
            &mut extra_markers,
            directive_occurrences,
            parent_line.raw.start,
            parent_line.raw.end,
            false,
            options.task_tag_catalog(),
        )?;
        let extra_schedule = extra_markers.scheduled_offset.is_some();
        let extra_priority = extra_markers.priority_level.is_some();
        let extra_snooze = extra_markers.snooze.is_some();
        let extra_task_tag_error =
            crate::native::task_tag_policy::first_existing_task_error(
                &extra_markers.task_tags,
                options.task_tag_catalog(),
            );
        let extra_fresh_token = extra_markers
            .fresh
            .as_ref()
            .map(|fresh| fresh.token().to_string());
        match parse_pomodoro_link_item(
            item,
            parent_line,
            forced_route,
            forced_section,
        ) {
            Ok(Some(mut outcome)) => {
                // Masked `%z` must fall through to the snooze gate, matching
                // a leftover `z:` extra before retirement. Schedule and
                // priority extras still win over close-selection errors.
                if let Some(fresh_token) = extra_fresh_token.clone() {
                    return Err(super::directive::fresh_existing_task_error(
                        &fresh_token,
                    ));
                } else if let Some(error) = extra_task_tag_error.clone() {
                    return Err(error);
                } else if extra_snooze {
                    // fall through
                } else if extra_schedule {
                    return Err(
                        POMODORO_LINK_SCHEDULE_CONFLICT_ERROR.to_string()
                    );
                } else if extra_priority {
                    return Err(
                        POMODORO_LINK_PRIORITY_CONFLICT_ERROR.to_string()
                    );
                } else {
                    outcome.parsed.scheduled_offset =
                        extra_markers.scheduled_offset;
                    outcome.parsed.priority_level =
                        extra_markers.priority_level;
                    outcome.parsed.snooze = extra_markers.snooze;
                    outcome.parsed.fresh = extra_markers.fresh;
                    outcome.parsed.task_tags = extra_markers.task_tags;
                    return Ok(outcome);
                }
            }
            Err(error) => {
                if let Some(fresh_token) = extra_fresh_token.clone() {
                    return Err(super::directive::fresh_existing_task_error(
                        &fresh_token,
                    ));
                } else if let Some(error) = extra_task_tag_error.clone() {
                    return Err(error);
                } else if extra_snooze {
                    // fall through
                } else if extra_schedule {
                    return Err(
                        POMODORO_LINK_SCHEDULE_CONFLICT_ERROR.to_string()
                    );
                } else if extra_priority {
                    return Err(
                        POMODORO_LINK_PRIORITY_CONFLICT_ERROR.to_string()
                    );
                } else {
                    return Err(error);
                }
            }
            Ok(None) => {}
        }
    }
    if listen && clip.is_some() {
        return Err(super::directive::directive_not_applicable_error());
    }
    if listen && note {
        return Err(super::directive::directive_not_applicable_error());
    }
    if listen {
        if !directive_occurrences
            .iter()
            .any(super::directive::is_task_occurrence)
            && let Some(outcome) = claim_reference_item(
                item,
                options,
                has_dependencies,
                forced_route,
                true,
            )
        {
            if clip.is_some() {
                return Err(super::directive::directive_not_applicable_error());
            }
            return Ok(outcome);
        }
        return Err(super::directive::directive_not_applicable_error());
    }
    if note && forced_route.is_some() {
        return Err(pomodoro_note_forced_route_conflict_error());
    }
    if clip.is_none()
        && !directive_occurrences
            .iter()
            .any(super::directive::is_task_occurrence)
        && let Some(outcome) = claim_reference_item(
            item,
            options,
            has_dependencies,
            forced_route,
            false,
        )
    {
        return Ok(outcome);
    }
    // Dependency modifiers leave the token stream before terminal-marker
    // extraction and route selection see it, exactly like the editor
    // line pass: the remaining tokens resolve like a draft without them.
    let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
    let parent_tokens = super::pomodoro_literal::merge_leading_literal_token(
        &parent_line.raw,
        parent_tokens,
    );
    let (parent_tokens, parent_line_dependencies) = extract_line_dependencies(
        parent_tokens,
        parent_line.raw.text,
        parent_line.raw.start,
        true,
    );
    let parent_tokens = unescape_execution_tokens(
        parent_tokens,
        &parent_line_dependencies.escapes,
    );
    let mut parent_outcome = if detect_route {
        match try_resolve_parent_target_run(
            parent_tokens,
            detect_route,
            options.priority_level_count,
        ) {
            Some(result) => result.map_err(|error| error.message)?.0,
            None => {
                // Re-tokenize for the singleton fallback: the probe above
                // consumed the original vector.
                let retry = tokenize_line_with_spans(&parent_line.raw);
                let retry =
                    super::pomodoro_literal::merge_leading_literal_token(
                        &parent_line.raw,
                        retry,
                    );
                let (retry, _) = extract_line_dependencies(
                    retry,
                    parent_line.raw.text,
                    parent_line.raw.start,
                    true,
                );
                let retry = unescape_execution_tokens(
                    retry,
                    &parent_line_dependencies.escapes,
                );
                resolve_line_with(
                    retry,
                    true,
                    detect_route,
                    options.priority_level_count,
                )?
            }
        }
    } else {
        resolve_line_with(
            parent_tokens,
            true,
            detect_route,
            options.priority_level_count,
        )?
    };
    if let Some(route) = parent_outcome.route.as_ref()
        && let CaptureKind::Pomodoro { start: Some(_), .. } = &route.token.kind
        && let Some(message) = pomodoro_link_operator_body_error(
            parent_line.raw.text,
            &parent_outcome.body,
            &route.marker_text,
        )
    {
        return Err(message);
    }
    if let Some(target_run) = target_run
        && target_run.line == parent_line.line_number
    {
        apply_target_run_terminal_markers(
            &mut parent_outcome.markers,
            &target_run.terminal_markers,
        )?;
    }
    apply_task_directives_to_markers(
        &mut parent_outcome.markers,
        directive_occurrences,
        parent_line.raw.start,
        parent_line.raw.end,
        false,
        options.task_tag_catalog(),
    )?;
    declarations.extend(global_declarations_from_tokens(
        parent_outcome.declarations,
        parent_line.line_number,
    ));
    let parent_body_is_empty = parent_outcome.body.is_empty();
    let parent_is_toggle_candidate = matches!(
        parent_outcome.route.as_ref().map(|route| &route.token.kind),
        Some(
            CaptureKind::SubBullet {
                target: SubBulletTarget::BlockId(_),
                ..
            } | CaptureKind::TaskToggle { .. }
        )
    );
    let parent_is_pomodoro_candidate = matches!(
        parent_outcome.route.as_ref().map(|route| &route.token.kind),
        Some(CaptureKind::Pomodoro { .. })
    );
    // An ownerless dependency item (`&foo:bar` with no local marker)
    // defers its missing-dependent diagnostic until draft resolution
    // retries after `@@` inheritance.
    let defers_dependency_owner = has_dependencies
        && parent_body_is_empty
        && parent_outcome.route.is_none();
    // Bodyless `%n %c` writes the clip lines directly as Pomodoro notes
    // with no wrapper (phase clip-projects). A `%n` item whose only
    // content is its line-owned clip stays a Pomodoro note.
    let bodyless_pomodoro_clip = note && clip.is_some();
    if parent_body_is_empty
        && !parent_is_toggle_candidate
        && !parent_is_pomodoro_candidate
        && !defers_dependency_owner
        && !bodyless_pomodoro_clip
    {
        return Err(missing_text_error());
    }

    let parent_is_project_note = matches!(
        parent_outcome.route.as_ref().map(|route| &route.token.kind),
        Some(CaptureKind::ProjectNote { .. })
    );
    // The project-note marker may sit on a child line: a sealed marker
    // there routes the whole item, so every sibling takes the ID rule.
    // Deeper children count only where the loop below admits them.
    let child_seals_note = admitted_child_lines(item, child_lines)
        .iter()
        .any(|(_, authored)| child_line_seals_project_note(authored.body));
    let parent_takes_ids = parent_is_project_note || child_seals_note;
    let mut aggregate = AggregateMarkers::default();
    aggregate.clip = clip;
    aggregate.absorb(parent_outcome.markers, parent_outcome.route)?;

    let mut sub_bullets = Vec::new();
    let mut sub_bullet_lines = Vec::new();
    let mut sub_bullet_stripped = Vec::new();
    let mut sub_bullet_moves: Vec<Option<MoveBulletHit>> = Vec::new();
    let mut sub_bullet_marks: Vec<Option<char>> = Vec::new();
    let mut has_first_level_owner = false;
    let mut level_gate = ReqLevelGate::new(REQ_FREE_LEVELS);
    for line in child_lines {
        let line_number = line.line_number;
        // The item's kind is final only after every child line, so deeper
        // lines pass a lexical gate here and the host-aware resolver
        // re-checks them below. Refusal copy reads the host known so far.
        let nests_reqs = || {
            provisional_req_host(
                aggregate.route.as_ref().map(|route| &route.token.kind),
                &parent_outcome.body,
                forced_route.is_some(),
                forced_section.is_some(),
                note,
            )
            .nests_reqs()
        };
        let authored = match classify_authored_line(line.raw) {
            AuthoredLineClass::EmptyOrPlaceholder => {
                refuse_empty_child_task_directives(
                    directive_occurrences,
                    line.raw.start,
                    line.raw.end,
                    line_number,
                    options.task_tag_catalog(),
                )?;
                if let Some(depth) =
                    super::clip_placement::placeholder_bullet_depth(
                        line.raw.text,
                    )
                    && let Some(slot) = super::clip_placement::slot_bullet(
                        depth,
                        directive_occurrences,
                        line_number,
                        line.raw.start,
                        line.raw.end,
                        sub_bullets.len() + 1,
                    )
                {
                    if depth.is_nested() && !has_first_level_owner {
                        return Err(orphaned_nested_bullet_error(line_number));
                    }
                    sub_bullets.push(slot);
                    sub_bullet_lines.push(line_number);
                    sub_bullet_stripped.push(None);
                    sub_bullet_moves.push(None);
                    let mark = leading_checkbox(line.raw.text);
                    sub_bullet_marks.push(mark);
                    level_gate.push(depth.level(), mark.is_some());
                    if depth.is_first() {
                        has_first_level_owner = true;
                    }
                }
                continue;
            }
            AuthoredLineClass::Item(authored)
                if level_gate.admits(authored.depth.level()) =>
            {
                authored
            }
            AuthoredLineClass::Invalid
                if is_deep_placeholder_row(line.raw.text) && nests_reqs() =>
            {
                continue;
            }
            AuthoredLineClass::Item(_) => {
                return Err(invalid_child_line_message(
                    line_number,
                    nests_reqs(),
                ));
            }
            AuthoredLineClass::Invalid => {
                return Err(invalid_child_line_error(line_number));
            }
        };
        if authored.depth.is_nested() && !has_first_level_owner {
            return Err(orphaned_nested_bullet_error(line_number));
        }
        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: line.raw.end,
        };
        let tokens = tokenize_line_with_spans(&child_line);
        let (mut tokens, child_line_dependencies) = extract_line_dependencies(
            tokens,
            child_line.text,
            child_line.start,
            false,
        );
        // Project-note task bullets take the list ID rule: the ID may sit
        // anywhere in the trailing marker run, so it leaves before marker
        // extraction and schedule/priority markers behind it still resolve.
        let child_stripped = if parent_takes_ids {
            strip_trailing_task_id(&mut tokens)
        } else {
            None
        };
        // Any other task's rows keep the token in their text.
        let row_id = if parent_takes_ids {
            None
        } else {
            super::row_ids::trailing_caret(&tokens)
                .as_ref()
                .and_then(super::row_ids::row_block_id)
        };
        let tokens =
            unescape_execution_tokens(tokens, &child_line_dependencies.escapes);
        let mut outcome = if detect_route {
            match try_resolve_child_target_run(
                tokens,
                detect_route,
                options.priority_level_count,
            ) {
                Some(result) => result.map_err(|error| error.message)?.0,
                None => {
                    let retry = tokenize_line_with_spans(&child_line);
                    let (mut retry, _) = extract_line_dependencies(
                        retry,
                        child_line.text,
                        child_line.start,
                        false,
                    );
                    if parent_takes_ids {
                        let _ = strip_trailing_task_id(&mut retry);
                    }
                    let retry = unescape_execution_tokens(
                        retry,
                        &child_line_dependencies.escapes,
                    );
                    resolve_line_with(
                        retry,
                        false,
                        detect_route,
                        options.priority_level_count,
                    )?
                }
            }
        } else {
            resolve_line_with(
                tokens,
                false,
                detect_route,
                options.priority_level_count,
            )?
        };
        if let Some(target_run) = target_run
            && target_run.line == line_number
        {
            apply_target_run_terminal_markers(
                &mut outcome.markers,
                &target_run.terminal_markers,
            )?;
        }
        apply_task_directives_to_markers(
            &mut outcome.markers,
            directive_occurrences,
            line.raw.start,
            line.raw.end,
            true,
            options.task_tag_catalog(),
        )?;
        declarations.extend(global_declarations_from_tokens(
            outcome.declarations,
            line_number,
        ));
        // Move bullets claim the line from its raw shape before the
        // trailing-ID rule runs; the project-note post-pass interprets
        // the hit and the line never reaches the new-task path.
        let move_hit = overlay_task_directives_on_move(
            (parent_takes_ids && authored.depth.is_first())
                .then(|| {
                    super::move_bullet::scan_move_bullet(
                        authored.body,
                        authored.body_start,
                        item.source,
                    )
                })
                .flatten(),
            directive_occurrences,
            line.raw.start,
            line.raw.end,
        );
        let drawer_hit = authored
            .depth
            .is_first()
            .then(|| super::drawer_bullet::scan_leading(authored.body, 0))
            .flatten();
        if let Some(hit) = drawer_hit.as_ref() {
            use super::drawer_bullet::DrawerBulletHit;
            match hit {
                DrawerBulletHit::Incomplete { .. } => {
                    return Err(super::drawer_bullet::incomplete_drawer_error());
                }
                DrawerBulletHit::Invalid { raw, .. } => {
                    if raw.starts_with('"')
                        || raw.starts_with('“')
                        || !raw.starts_with('#')
                    {
                        return Err(
                            super::drawer_bullet::invalid_quoted_drawer_error(
                                raw,
                            ),
                        );
                    }
                    return Err(INVALID_DRAWER_ERROR.to_string());
                }
                DrawerBulletHit::Complete { leftover, .. }
                    if !leftover.is_empty() =>
                {
                    return Err(
                        super::drawer_bullet::drawer_bullet_text_error(),
                    );
                }
                DrawerBulletHit::Complete { .. }
                | DrawerBulletHit::Escaped { .. } => {}
            }
        }
        // A stripped task ID defers to the post-pass, which reports the
        // ID refusal in step order (marker, parent, children in source
        // order, then unused `#pomodoro`). The loop below only refuses
        // ID-less emptied children.
        let id_pending = child_stripped.is_some();
        if outcome.body.is_empty() && drawer_hit.is_none() && !id_pending {
            // A child holding only dependency modifiers contributes no
            // empty bullet; any other emptied child stays an error.
            if child_line_dependencies.stripped_tokens > 0 {
                continue;
            }
            return Err(empty_child_after_markers_error(line_number));
        }
        aggregate.absorb(outcome.markers, outcome.route)?;
        let (body, drawer) = match drawer_hit {
            Some(super::drawer_bullet::DrawerBulletHit::Escaped { .. }) => (
                super::drawer_bullet::unescape_escaped_body(&outcome.body),
                None,
            ),
            Some(super::drawer_bullet::DrawerBulletHit::Complete {
                selector,
                title,
                ..
            }) => (title, Some(selector)),
            Some(_) => (outcome.body, None),
            None => (outcome.body, None),
        };
        if body.is_empty() && drawer.is_none() && !id_pending {
            if child_line_dependencies.stripped_tokens > 0 {
                continue;
            }
            return Err(empty_child_after_markers_error(line_number));
        }
        sub_bullets.push(super::clip_placement::with_line_clip(
            AuthoredSubBullet {
                body,
                depth: authored.depth,
                task_id: None,
                move_task: None,
                move_choice: None,
                drawer,
                req: None,
                clip: None,
                source: None,
                slot: false,
                relationships: None,
                draft_row: None,
                row_id,
            },
            directive_occurrences,
            line_number,
            line.raw.start,
            line.raw.end,
            sub_bullets.len() + 1,
        ));
        sub_bullet_lines.push(line_number);
        sub_bullet_stripped.push(child_stripped);
        sub_bullet_moves.push(move_hit);
        let mark = leading_checkbox(authored.body);
        sub_bullet_marks.push(mark);
        level_gate.push(authored.depth.level(), mark.is_some());
        if authored.depth.is_first() {
            has_first_level_owner = true;
        }
    }

    if (forced_route.is_some() || forced_section.is_some())
        && !parent_is_pomodoro_candidate
    {
        let trimmed = parent_line.raw.text.trim();
        if trimmed.split_whitespace().count() == 1
            && is_pomodoro_marker_candidate(trimmed)
            && parse_pomodoro_route_token(trimmed).is_ok()
            && item.lines.len() == 1
        {
            return Err(
                "Pomodoro link capture cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the link alone".to_string(),
            );
        }
    }

    if parent_is_pomodoro_candidate && parent_body_is_empty {
        let marker_text = aggregate
            .route
            .as_ref()
            .map(|route| route.marker_text.clone());
        // An existing-task snooze (`@route:id %z<when>` or its `^route:id`
        // alias) carries only the snooze intent: it links no Pomodoro and
        // creates no task. These shape checks run before the relationship
        // gate below so both `bob capture` and `capture-parse` report the
        // same first failure. Suffix checks follow kind resolution.
        if let Some(snooze) = aggregate.snooze.as_ref() {
            if snooze.is_bare() {
                return Err(super::snooze::incomplete_snooze_error("%z"));
            }
            if aggregate.scheduled_offset.is_some() {
                return Err(super::snooze::snooze_schedule_conflict_error());
            }
            if aggregate.priority_level.is_some() {
                return Err(super::snooze::snooze_priority_conflict_error());
            }
            if aggregate.clip.is_some() {
                return Err(super::snooze::snooze_existing_clip_error());
            }
            if !sub_bullets.is_empty() {
                return Err(super::snooze::snooze_existing_children_error());
            }
        }
        let extras = aggregate.clip.is_some()
            || aggregate.scheduled_offset.is_some()
            || aggregate.priority_level.is_some()
            || aggregate.fresh.is_some()
            || !aggregate.task_tags.is_empty()
            || !sub_bullets.is_empty();
        if has_dependencies
            && extras
            && !owner_marker_is_suffixed(marker_text.as_deref().unwrap_or(""))
        {
            let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
            return Err(refuse_relationship_needs_text(
                &item_dependencies,
                marker_text.as_deref().unwrap_or("@route:id"),
                &parent_tokens,
                aggregate.clip.is_some(),
                !sub_bullets.is_empty(),
                directive_occurrences,
            ));
        }
        if forced_route.is_some() || forced_section.is_some() {
            return Err(
                "Pomodoro link capture cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the link alone".to_string(),
            );
        }
        let link_closes = matches!(
            aggregate.route.as_ref().map(|route| &route.token.kind),
            Some(CaptureKind::Pomodoro { close: Some(_), .. })
        );
        if !has_dependencies {
            // A non-close link files its `%c` as notes on the linked
            // task; a link close writes a Work Log and keeps refusing.
            if aggregate.clip.is_some() && link_closes {
                return Err("Pomodoro link capture cannot be combined with %c"
                    .to_string());
            }
            if aggregate.scheduled_offset.is_some() {
                return Err("Pomodoro link capture cannot be combined with %s"
                    .to_string());
            }
            if aggregate.priority_level.is_some() {
                return Err("Pomodoro link capture cannot be combined with %p"
                    .to_string());
            }
            if matches!(
                aggregate.route.as_ref().map(|route| &route.token.kind),
                Some(CaptureKind::Pomodoro { close: Some(_), .. })
            ) && !sub_bullets.is_empty()
            {
                return Err(
                    "Pomodoro link capture cannot be combined with authored child bullets".to_string(),
                );
            }
        }
        let (route, kind) = match aggregate.route {
            Some(line_route) => (line_route.token.route, line_route.token.kind),
            None => (None, CaptureKind::Task),
        };
        let CaptureKind::Pomodoro {
            block_id,
            pomodoro_name,
            pomodoro_name_is_literal,
            start,
            close,
        } = kind
        else {
            return Err(missing_text_error());
        };
        if aggregate.snooze.is_some() {
            if start.is_some() {
                return Err(super::snooze::snooze_start_conflict_error());
            }
            if close.is_some() {
                return Err(super::snooze::snooze_close_conflict_error());
            }
            if pomodoro_name.is_some() {
                return Err(super::snooze::snooze_session_conflict_error());
            }
        }
        let spelling = if marker_text
            .as_deref()
            .is_some_and(|marker| marker.starts_with('^'))
        {
            PomodoroLinkSpelling::Caret
        } else {
            PomodoroLinkSpelling::At
        };
        let link_kind = CaptureKind::PomodoroLink {
            block_id,
            pomodoro_name,
            pomodoro_name_is_literal,
            start,
            close,
            spelling,
        };
        super::drawer_bullet::finish_execution_drawer_bullets(
            &link_kind,
            &parent_outcome.body,
            &mut sub_bullets,
        )?;
        apply_execution_reqs(
            &link_kind,
            &parent_outcome.body,
            REQ_FREE_LEVELS,
            &mut sub_bullets,
            &sub_bullet_lines,
            &sub_bullet_marks,
        )?;
        // Bare `@route:id` / `^route:id` aliases select the same existing
        // dependent as `@route+id`; a suffixed link rejects.
        let (dependencies, dependency_target) = execution_item_dependencies(
            &item_dependencies,
            &link_kind,
            route.as_deref(),
            true,
            false,
            marker_text.as_deref(),
        )?;
        return Ok(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: String::new(),
                clip: None,
                route,
                kind: link_kind,
                scheduled_offset: None,
                priority_level: None,
                fresh: aggregate.fresh.clone(),
                task_tags: aggregate.task_tags.clone(),
                snooze: aggregate.snooze.clone(),
                sub_bullets,
                dependencies,
                blocked_tasks: execution_blocked_tasks(&item_dependencies),
                relations: execution_relations(&item_dependencies),
                dependency_target,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            declarations,
            marker_text,
        ));
    }

    if let Some(section) = forced_section {
        let Some(route) = forced_route else {
            return Err("--section requires --route".to_string());
        };
        if section.trim().is_empty() {
            return Err("--section must not be empty".to_string());
        }
        let route = normalize_forced_route(route)?;
        if has_dependencies {
            return Err(unsupported_target_relation_error(
                "section-bullet",
                relationship_sigil,
            ));
        }
        let kind = CaptureKind::Bullet {
            section_prefix: Some(section.to_string()),
            exact: true,
            block_id: None,
        };
        super::drawer_bullet::finish_execution_drawer_bullets(
            &kind,
            &parent_outcome.body,
            &mut sub_bullets,
        )?;
        apply_execution_reqs(
            &kind,
            &parent_outcome.body,
            REQ_FREE_LEVELS,
            &mut sub_bullets,
            &sub_bullet_lines,
            &sub_bullet_marks,
        )?;
        return Ok(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: parent_outcome.body,
                clip: aggregate.clip,
                route: Some(route),
                kind,
                scheduled_offset: aggregate.scheduled_offset,
                priority_level: aggregate.priority_level,
                snooze: aggregate.snooze.clone(),
                fresh: aggregate.fresh.clone(),
                task_tags: aggregate.task_tags.clone(),
                sub_bullets,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            declarations,
            aggregate
                .route
                .as_ref()
                .map(|route| route.marker_text.clone()),
        ));
    }

    if let Some(route) = forced_route {
        let route = normalize_forced_route(route)?;
        // `--route` routes a new task with dependencies; it never turns
        // an ownerless modifier into an existing-task update.
        let (dependencies, dependency_target) = if has_dependencies {
            if parent_outcome.body.is_empty() && sub_bullets.is_empty() {
                return Err(ownerless_relation_error(relationship_sigil));
            }
            (
                execution_dependencies(&item_dependencies),
                Some(ParsedDependencyTarget {
                    kind: ParsedDependencyTargetKind::NewTask,
                    route: Some(route.clone()),
                    block_id: None,
                    inherited: false,
                }),
            )
        } else {
            (Vec::new(), None)
        };
        super::drawer_bullet::finish_execution_drawer_bullets(
            &CaptureKind::Task,
            &parent_outcome.body,
            &mut sub_bullets,
        )?;
        apply_execution_reqs(
            &CaptureKind::Task,
            &parent_outcome.body,
            REQ_FREE_LEVELS,
            &mut sub_bullets,
            &sub_bullet_lines,
            &sub_bullet_marks,
        )?;
        return Ok(parsed_capture_item_outcome(
            item,
            ParsedCaptureText {
                body: parent_outcome.body,
                clip: aggregate.clip,
                route: Some(route),
                kind: CaptureKind::Task,
                scheduled_offset: aggregate.scheduled_offset,
                priority_level: aggregate.priority_level,
                snooze: aggregate.snooze.clone(),
                fresh: aggregate.fresh.clone(),
                task_tags: aggregate.task_tags.clone(),
                sub_bullets,
                dependencies,
                blocked_tasks: execution_blocked_tasks(&item_dependencies),
                relations: execution_relations(&item_dependencies),
                dependency_target,
                type_marker: None,
                merge_in: None,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            },
            declarations,
            aggregate
                .route
                .as_ref()
                .map(|route| route.marker_text.clone()),
        ));
    }

    let local_destination_marker = aggregate
        .route
        .as_ref()
        .map(|route| route.marker_text.clone());
    if note && aggregate.route.is_some() {
        return Err(pomodoro_note_route_conflict_error());
    }
    let route_for_multi_note = aggregate
        .route
        .as_ref()
        .and_then(|route| route.token.route.as_deref())
        .map(str::to_string);
    let (route, kind) = match aggregate.route {
        Some(line_route) => (line_route.token.route, line_route.token.kind),
        None => (None, CaptureKind::Task),
    };
    let kind = if note {
        CaptureKind::PomodoroNote
    } else {
        kind
    };
    let route = if note { None } else { route };
    // Schedule, priority, and `%c` stay task-creation modifiers: a
    // dependency-only item carrying them mixes a second
    // action into an existing-task update instead of failing silently.
    let has_creation_modifiers = aggregate.clip.is_some()
        || aggregate.scheduled_offset.is_some()
        || aggregate.priority_level.is_some()
        || aggregate.snooze.is_some()
        || aggregate.fresh.is_some()
        || !aggregate.task_tags.is_empty();
    // A note-less `@route+id` item with first-level bullets is the
    // multi-note form: its bullets are notes, not children requiring
    // parent text, and `&`/`*`/`~` keep the target as owner.
    let is_multi_note_candidate = matches!(kind, CaptureKind::SubBullet { .. })
        && parent_body_is_empty
        && sub_bullets.iter().any(|bullet| bullet.depth.is_first());
    // `@route+id &dep %c` keeps the target as owner: the line-owned `%c`
    // files clipboard notes on it, exactly like `@route+id %c`, so it is
    // not a second action needing task text, and `%o:<tag>` beside those
    // notes tags the target. Schedule, priority, and the other
    // task-creation modifiers still need text.
    let clip_files_notes = matches!(kind, CaptureKind::SubBullet { .. });
    let tags_need_text = !aggregate.task_tags.is_empty()
        && !(clip_files_notes && aggregate.clip.is_some());
    let needs_text_modifiers = (aggregate.clip.is_some() && !clip_files_notes)
        || aggregate.scheduled_offset.is_some()
        || aggregate.priority_level.is_some()
        || aggregate.snooze.is_some()
        || aggregate.fresh.is_some()
        || tags_need_text;
    debug_assert!(!needs_text_modifiers || has_creation_modifiers);
    if has_dependencies
        && parent_body_is_empty
        && (needs_text_modifiers || !sub_bullets.is_empty())
        && !owner_marker_is_suffixed(
            local_destination_marker.as_deref().unwrap_or(""),
        )
        && !is_multi_note_candidate
    {
        let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
        return Err(refuse_relationship_needs_text(
            &item_dependencies,
            local_destination_marker.as_deref().unwrap_or("@route+id"),
            &parent_tokens,
            aggregate.clip.is_some(),
            !sub_bullets.is_empty(),
            directive_occurrences,
        ));
    }
    let sase_active = sase_scan.is_some_and(|scan| !scan.is_empty());
    let sase_clear_only = sase_scan
        .is_some_and(super::sase_block::CollectedSaseItem::is_clear_only);
    let snooze_present = aggregate.snooze.is_some();
    let kind = resolve_sub_bullet_kind_with_sase(
        kind,
        parent_body_is_empty,
        sub_bullets.is_empty(),
        aggregate.scheduled_offset,
        aggregate.priority_level,
        aggregate.clip.is_some(),
        aggregate.fresh.is_some(),
        &aggregate.task_tags,
        route_for_multi_note.as_deref(),
        sase_active,
        sase_clear_only,
        snooze_present,
    )?;
    refuse_marker_only_relationships(
        &kind,
        item_dependencies.has_entries(),
        sase_clear_only,
    )?;
    if matches!(kind, CaptureKind::PomodoroNote) {
        if aggregate.scheduled_offset.is_some() {
            return Err(pomodoro_note_schedule_conflict_error());
        }
        if aggregate.priority_level.is_some() {
            return Err(pomodoro_note_priority_conflict_error());
        }
    }
    if let CaptureKind::Pomodoro { start: Some(_), .. } = &kind {
        if aggregate.scheduled_offset.is_some() {
            return Err(POMODORO_START_SCHEDULE_CONFLICT_ERROR.to_string());
        }
        if aggregate.priority_level.is_some() {
            return Err(POMODORO_START_PRIORITY_CONFLICT_ERROR.to_string());
        }
    }
    if let CaptureKind::Pomodoro { close: Some(_), .. } = &kind {
        if aggregate.scheduled_offset.is_some() {
            return Err(POMODORO_CLOSE_SCHEDULE_CONFLICT_ERROR.to_string());
        }
        if aggregate.priority_level.is_some() {
            return Err(POMODORO_CLOSE_PRIORITY_CONFLICT_ERROR.to_string());
        }
    }
    // A project-note `#pomodoro` name picks the Pomodoro that ` :<id>`
    // Task Links go under. The trailing-ID post-pass below strips accepted
    // IDs from bodies and records them on the sub-bullets; a name with no
    // ` :` task stays unused. Move bullets (`- ^<id>` / `- :<id>`) are
    // interpreted first from their lexer hits, in the same source order, so
    // a claimed line never reaches the new-task path.
    let mut has_link_task = false;
    if matches!(kind, CaptureKind::ProjectNote { .. }) {
        let mut pass = ProjectTaskPass::new();
        if let Some(message) = pass.check_parent(&parent_outcome.body) {
            return Err(message);
        }
        let route_name = route.as_deref();
        let new_id = match &kind {
            CaptureKind::ProjectNote { block_id, .. } => {
                Some(block_id.as_str())
            }
            _ => None,
        };
        let mut owner_body: Option<String> = None;
        for index in 0..sub_bullets.len() {
            let line_number = sub_bullet_lines[index];
            if sub_bullets[index].depth.is_first() {
                let (_, body) = split_leading_checkbox(
                    sub_bullets[index].body.trim_start(),
                );
                owner_body = Some(body.trim().to_string());
            }
            if route_name.is_some()
                && let Some(hit) = sub_bullet_moves[index].clone()
            {
                let route_name =
                    route_name.expect("gated on route presence above");
                match interpret_execution_move(
                    hit,
                    &mut pass,
                    &sub_bullets,
                    index,
                    line_number,
                    route_name,
                    new_id.unwrap_or_default(),
                ) {
                    Ok(ExecutionMoveOutcome::Move(move_bullet)) => {
                        sub_bullets[index].body.clear();
                        sub_bullets[index].move_task = Some(move_bullet);
                    }
                    Ok(ExecutionMoveOutcome::Choice(choice)) => {
                        sub_bullets[index].body.clear();
                        sub_bullets[index].move_choice = Some(choice);
                    }
                    Err(message) => return Err(message),
                }
                continue;
            }
            let stripped = sub_bullet_stripped.get(index).cloned().flatten();
            match pass.check_child(
                stripped,
                &sub_bullets[index].body,
                sub_bullets[index].depth,
                line_number,
            ) {
                ChildTaskOutcome::Ignore => {}
                ChildTaskOutcome::Row(row_id) => {
                    super::row_ids::keep_in_body(
                        &mut sub_bullets[index].body,
                        &row_id,
                    );
                    sub_bullets[index].row_id = Some(row_id);
                }
                ChildTaskOutcome::Unfinished { sigil } => {
                    return Err(unfinished_project_task_id_error(
                        sigil,
                        owner_body
                            .as_deref()
                            .unwrap_or(&sub_bullets[index].body),
                    ));
                }
                ChildTaskOutcome::Error { message, .. } => {
                    return Err(message);
                }
                ChildTaskOutcome::Accept { sigil, id } => {
                    if let Some(move_line) = pass.move_line_for(&id) {
                        return Err(
                            super::move_bullet::move_bullet_id_collision_error(
                                &id,
                                route_name.unwrap_or_default(),
                                move_line,
                                line_number,
                            ),
                        );
                    }
                    sub_bullets[index].task_id = Some(ProjectTaskId {
                        block_id: id,
                        link: sigil == ':',
                    });
                }
            }
        }
        has_link_task = pass.has_link || pass.choice_line.is_some();
    }
    if let CaptureKind::ProjectNote {
        pomodoro_name: Some(name),
        form,
        ..
    } = &kind
        && !has_link_task
        && *form == super::model::ProjectNoteForm::Create
    {
        return Err(unused_project_note_pomodoro_error(name));
    }
    super::drawer_bullet::finish_execution_drawer_bullets(
        &kind,
        &parent_outcome.body,
        &mut sub_bullets,
    )?;
    let had_sub_bullets = !sub_bullets.is_empty();
    apply_execution_reqs(
        &kind,
        &parent_outcome.body,
        REQ_FREE_LEVELS,
        &mut sub_bullets,
        &sub_bullet_lines,
        &sub_bullet_marks,
    )?;
    // A note-less `@route+id` whose only bullets were empty requirement
    // placeholders reads like `@route+id` plus a marker-only `- ` row.
    let kind = if had_sub_bullets
        && sub_bullets.is_empty()
        && matches!(kind, CaptureKind::SubBullet { .. })
    {
        let kind = resolve_sub_bullet_kind_with_sase(
            kind,
            parent_body_is_empty,
            true,
            aggregate.scheduled_offset,
            aggregate.priority_level,
            aggregate.clip.is_some(),
            aggregate.fresh.is_some(),
            &aggregate.task_tags,
            route_for_multi_note.as_deref(),
            sase_active,
            sase_clear_only,
            snooze_present,
        )?;
        refuse_marker_only_relationships(
            &kind,
            item_dependencies.has_entries(),
            sase_clear_only,
        )?;
        kind
    } else {
        kind
    };
    // A recognized snooze intent rides the item into the capture dispatch
    // adapter, which stages it in the shared batch transaction. Only
    // task shapes carry it: every other kind refuses here with snooze
    // teaching copy so no intent falls through to ordinary writes.
    if let Some(snooze) = aggregate.snooze.as_ref() {
        if snooze.is_bare() {
            return Err(super::snooze::incomplete_snooze_error("%z"));
        }
        if aggregate.scheduled_offset.is_some() {
            return Err(super::snooze::snooze_schedule_conflict_error());
        }
        if aggregate.priority_level.is_some() {
            return Err(super::snooze::snooze_priority_conflict_error());
        }
        match &kind {
            CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {}
            CaptureKind::Pomodoro {
                pomodoro_name,
                start,
                close,
                ..
            }
            | CaptureKind::PomodoroLink {
                pomodoro_name,
                start,
                close,
                ..
            } => {
                if start.is_some() {
                    return Err(super::snooze::snooze_start_conflict_error());
                }
                if close.is_some() {
                    return Err(super::snooze::snooze_close_conflict_error());
                }
                if pomodoro_name.is_some() {
                    return Err(super::snooze::snooze_session_conflict_error());
                }
            }
            CaptureKind::TaskToggle { .. } => {
                return Err(super::snooze::snooze_drop_conflict_error());
            }
            other => {
                return Err(super::snooze::snooze_unsupported_kind_error(
                    snooze_unsupported_kind_detail(other),
                ));
            }
        }
    }
    // A new project owns no relationships: its rows do. Only the parent
    // line's modifiers go to the item, where the ownership check below
    // refuses them.
    let rows_own_relationships =
        matches!(kind, CaptureKind::ProjectNote { .. });
    let item_dependencies = if rows_own_relationships {
        parent_line_relationships(&relationship_lines)
    } else {
        item_dependencies
    };
    let (dependencies, dependency_target) = execution_item_dependencies(
        &item_dependencies,
        &kind,
        route.as_deref(),
        parent_outcome.body.is_empty(),
        has_creation_modifiers,
        local_destination_marker.as_deref(),
    )?;
    if rows_own_relationships {
        // A row's modifiers deferred the missing-text gate above for an
        // item that might still inherit its owner; a project never does.
        if parent_outcome.body.is_empty() {
            return Err(missing_text_error());
        }
        if let Some(misplaced) = assign_row_relationships(
            &relationship_lines,
            item.source,
            &mut sub_bullets,
        )
        .first()
        {
            return Err(misplaced.message.clone());
        }
    }
    Ok(parsed_capture_item_outcome(
        item,
        ParsedCaptureText {
            body: parent_outcome.body,
            clip: aggregate.clip,
            route,
            kind,
            scheduled_offset: aggregate.scheduled_offset,
            priority_level: aggregate.priority_level,
            snooze: aggregate.snooze.clone(),
            fresh: aggregate.fresh.clone(),
            task_tags: aggregate.task_tags.clone(),
            sub_bullets,
            dependencies,
            blocked_tasks: execution_blocked_tasks(&item_dependencies),
            relations: execution_relations(&item_dependencies),
            dependency_target,
            type_marker: None,
            merge_in: None,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        },
        declarations,
        local_destination_marker,
    ))
}

/// The requirement host an execution item has so far, while its child
/// lines are still being read: forced destinations and `%n` decide first,
/// then the destination marker seen so far, else a new task.
fn provisional_req_host(
    kind: Option<&CaptureKind>,
    parent_body: &str,
    forced_route: bool,
    forced_section: bool,
    note: bool,
) -> ReqHost {
    if note || forced_section {
        return ReqHost::Ineligible;
    }
    if forced_route {
        return ReqHost::NewTask;
    }
    ReqHost::from_kind(kind.unwrap_or(&CaptureKind::Task), parent_body)
}

/// Resolve an execution item's requirement positions once its kind is
/// final, as `String` errors for the main parse path (their codes come
/// from `req_bullets::code_for_message`).
fn apply_execution_reqs(
    kind: &CaptureKind,
    parent_body: &str,
    free_levels: u8,
    sub_bullets: &mut Vec<AuthoredSubBullet>,
    line_numbers: &[usize],
    marks: &[Option<char>],
) -> Result<(), String> {
    super::req_bullets::apply_to_execution(
        ReqHost::from_kind(kind, parent_body),
        parent_body,
        free_levels,
        sub_bullets,
        line_numbers,
        marks,
    )
    .map_err(|refusal| refusal.message)
}

/// Finish dependency ownership after `@@` inheritance: a locally owned
/// new task keeps its target but adopts an inherited route, and an
/// ownerless item retries against the inherited parent (or reports the
/// ownerless diagnostic). `inherited` is true when a global destination
/// was eligible to apply to this item.
pub(super) fn finish_item_dependency_target(
    parsed: &mut ParsedCaptureText,
    inherited: bool,
) -> Result<(), String> {
    if parsed.dependencies.is_empty()
        && parsed.blocked_tasks.is_empty()
        && parsed.relations.is_empty()
    {
        return Ok(());
    }
    if let Some(target) = parsed.dependency_target.as_mut() {
        if target.kind == ParsedDependencyTargetKind::NewTask
            && !target.inherited
            && target.route.is_none()
            && let Some(route) = parsed.route.clone()
        {
            target.route = Some(route);
            target.inherited = inherited;
        }
        return Ok(());
    }
    // Ownerless sigil prefers `&`, then `*`, then `~` by earliest start.
    // `ParsedCaptureText` has no positions, so prefer `~` when only
    // relations name an owner.
    let ownerless_sigil = if !parsed.dependencies.is_empty() {
        b'&'
    } else if !parsed.blocked_tasks.is_empty() {
        b'*'
    } else {
        b'~'
    };
    if let Some(target) = finish_inherited_dependency_target(
        parsed.route.as_deref(),
        &parsed.kind,
        parsed.body.is_empty(),
        false,
        true,
        inherited,
        ownerless_sigil,
    )? {
        parsed.dependency_target = Some(target);
        return Ok(());
    }
    Err(ownerless_relation_error(ownerless_sigil))
}

/// Complete modifiers plus ownership for an execution item: empty when
/// the item carries none, otherwise the typed modifiers with the target
/// resolved from the finished kind (or deferred for `@@` inheritance).
pub(super) fn execution_item_dependencies(
    found: &ItemDependencySet,
    kind: &CaptureKind,
    route: Option<&str>,
    body_empty: bool,
    has_creation_modifiers: bool,
    local_marker_text: Option<&str>,
) -> Result<(Vec<ParsedDependency>, Option<ParsedDependencyTarget>), String> {
    if !found.has_entries() {
        return Ok((Vec::new(), None));
    }
    if matches!(kind, CaptureKind::Pomodoro { close: Some(_), .. })
        && !found.blocked_entries.is_empty()
    {
        return Err(close_blocked_task_error(
            local_marker_text.unwrap_or("@route:id=x"),
        ));
    }
    let target = resolve_execution_ownership(
        kind,
        route,
        body_empty,
        has_creation_modifiers,
        local_marker_text,
        found.sigil(),
    )?;
    Ok((execution_dependencies(found), target))
}

/// Decide whether a resolved `@route+block-id[#<type>]` marker stays an
/// ordinary sub-bullet capture or becomes a task toggle, once the finished
/// Resolve a `SubBullet` candidate once every semantic marker inside the
/// item -- not just the marker's own token -- is known. A toggle needs an
/// empty parent body, no authored children, and no other item-wide marker;
/// an item that looks like a toggle but fails one of those still needs text,
/// exactly like it always has. Every other kind passes through unchanged.
///
/// `%o:<tag>` and a recipe edit make a marker-only item a tag or recipe
/// edit. Beside notes they stay out of the kind: the item files its notes
/// under the same rules as without them, and the planner edits the task
/// first.
#[allow(clippy::too_many_arguments)]
fn resolve_sub_bullet_kind_with_sase(
    kind: CaptureKind,
    parent_body_is_empty: bool,
    sub_bullets_is_empty: bool,
    scheduled_offset: Option<u64>,
    priority_level: Option<u64>,
    clip_present: bool,
    fresh_present: bool,
    task_tags: &[super::model::TaskTagIntent],
    route: Option<&str>,
    has_sase_op: bool,
    sase_clear_only: bool,
    snooze_present: bool,
) -> Result<CaptureKind, String> {
    let no_other_item_markers = scheduled_offset.is_none()
        && priority_level.is_none()
        && !clip_present
        && !fresh_present
        && task_tags.is_empty();
    // A multi-note item decorates one note per bullet, so item-wide
    // single-note markers are refused with a teaching error naming the
    // user's route. `%c` is line-owned: the header's clip files notes on
    // the task after the authored notes, so it never refuses here.
    let multi_note_marker = || {
        super::drawer_bullet::multi_note_marker_message(
            route,
            scheduled_offset,
            priority_level,
            fresh_present,
        )
    };
    let files_notes =
        !parent_body_is_empty || !sub_bullets_is_empty || clip_present;
    if matches!(kind, CaptureKind::TaskToggle { .. }) {
        if has_sase_op {
            return Err(if sase_clear_only {
                super::sase_block::misplaced_sase_clear_error()
            } else {
                super::sase_block::existing_task_sase_mix_error()
            });
        }
        if !task_tags.is_empty() {
            return Err(
                super::super::task_tag_policy::existing_task_tag_mix_error(),
            );
        }
        if parent_body_is_empty && sub_bullets_is_empty && no_other_item_markers
        {
            return Ok(kind);
        }
        return Err(EXPLICIT_TOGGLE_ONLY_MARKER_ERROR.to_string());
    }
    let CaptureKind::SubBullet { target, section } = kind else {
        return Ok(kind);
    };
    if has_sase_op && let SubBulletTarget::BlockId(block_id) = &target {
        let tag_names = task_tags
            .iter()
            .map(|tag| tag.name.as_str())
            .collect::<Vec<_>>();
        let eligible = super::sase_block::existing_target_sase_eligible(
            route.is_some(),
            true,
            true,
            section.is_none(),
            parent_body_is_empty,
            sub_bullets_is_empty,
            scheduled_offset.is_none()
                && priority_level.is_none()
                && !clip_present
                && !fresh_present
                && !snooze_present,
            &tag_names,
        );
        if eligible {
            return Ok(CaptureKind::TaskSaseBlock {
                block_id: block_id.clone(),
            });
        }
        let shares_with_notes = files_notes
            && route.is_some()
            && super::sase_block::notes_item_takes_sase(
                !parent_body_is_empty,
                scheduled_offset.is_some() || priority_level.is_some(),
                fresh_present || snooze_present,
                &tag_names,
            );
        if !shares_with_notes {
            return Err(if sase_clear_only {
                super::sase_block::misplaced_sase_clear_error()
            } else {
                super::sase_block::existing_task_sase_mix_error()
            });
        }
    }
    // A marker-only `%o:<tag>` is a distinct kind so the planner edits only
    // the task line and cannot fall through to the Ensure-Next path.
    if !task_tags.is_empty()
        && !has_sase_op
        && let SubBulletTarget::BlockId(block_id) = &target
    {
        let eligible =
            super::super::task_tag_policy::existing_target_tag_eligible(
                route.is_some(),
                true,
                true,
                parent_body_is_empty,
                sub_bullets_is_empty,
                scheduled_offset.is_some()
                    || priority_level.is_some()
                    || clip_present
                    || fresh_present
                    || section.is_some(),
            );
        if eligible {
            return Ok(CaptureKind::TaskTag {
                block_id: block_id.clone(),
            });
        }
        // With no note to file, `%o` shares a marker-only target with
        // nothing else.
        if !files_notes {
            return Err(
                super::super::task_tag_policy::existing_task_tag_mix_error(),
            );
        }
    }
    // Clipboard notes: a note-less `@route+id` (or `@route+id#drawer`)
    // whose only extra is `%c` files the clipboard as notes directly
    // under that task. Item-wide single-note markers still refuse with
    // the multi-note teaching error.
    if parent_body_is_empty && sub_bullets_is_empty && clip_present {
        if let Some(drawer) = section.as_ref()
            && drawer.text.is_empty()
        {
            return Err(
                "`#` is incomplete: add a drawer (`#future-work`), or write `\\#` to keep a literal `#`"
                    .to_string(),
            );
        }
        if scheduled_offset.is_some() || priority_level.is_some() {
            return Err(multi_note_marker().unwrap_or_default());
        }
        return Ok(CaptureKind::SubBullet { target, section });
    }
    // A glued `#drawer` suffix always stays a drawer capture, never a
    // toggle. Plain `@route+id` without a drawer keeps the old
    // Ensure-Next toggle when the body is empty. A note-less item with
    // first-level bullets is the multi-note form: each bullet becomes
    // its own note.
    if let Some(drawer) = section {
        if drawer.text.is_empty() {
            return Err(
                "`#` is incomplete: add a drawer (`#future-work`), or write `\\#` to keep a literal `#`"
                    .to_string(),
            );
        }
        if parent_body_is_empty {
            if sub_bullets_is_empty {
                return Err(
                    "add the note text (`Postgres 17 minimum @foo+bar#notes`)"
                        .to_string(),
                );
            }
            if let Some(message) = multi_note_marker() {
                return Err(message);
            }
            return Ok(CaptureKind::SubBullet {
                target,
                section: Some(drawer),
            });
        }
        return Ok(CaptureKind::SubBullet {
            target,
            section: Some(drawer),
        });
    }
    // No drawer: plain child bullet. Empty bodies become Ensure-Next
    // toggles for plain block IDs; Ref targets stay sub-bullets.
    if parent_body_is_empty && sub_bullets_is_empty && no_other_item_markers {
        if let SubBulletTarget::BlockId(block_id) = target {
            return Ok(CaptureKind::TaskToggle {
                block_id,
                intent: TaskToggleIntent::EnsureNext,
            });
        }
        return Ok(CaptureKind::SubBullet {
            target,
            section: None,
        });
    }
    if parent_body_is_empty {
        if !sub_bullets_is_empty {
            if let Some(message) = multi_note_marker() {
                return Err(message);
            }
            return Ok(CaptureKind::SubBullet {
                target,
                section: None,
            });
        }
        return Err(missing_text_error());
    }
    Ok(CaptureKind::SubBullet {
        target,
        section: None,
    })
}

/// A marker-only tag or recipe edit takes no `&`/`*`/`~` link: those need a
/// note beside them, so the link's own item stays one clear action.
fn refuse_marker_only_relationships(
    kind: &CaptureKind,
    has_relationships: bool,
    sase_clear_only: bool,
) -> Result<(), String> {
    if !has_relationships {
        return Ok(());
    }
    match kind {
        CaptureKind::TaskTag { .. } => {
            Err(super::super::task_tag_policy::existing_task_tag_mix_error())
        }
        CaptureKind::TaskSaseBlock { .. } if sase_clear_only => {
            Err(super::sase_block::misplaced_sase_clear_error())
        }
        CaptureKind::TaskSaseBlock { .. } => {
            Err(super::sase_block::existing_task_sase_mix_error())
        }
        _ => Ok(()),
    }
}

pub(super) fn parsed_capture_item_outcome<'a>(
    item: &CaptureItem<'a>,
    parsed: ParsedCaptureText,
    declarations: Vec<GlobalDeclarationToken<'a>>,
    local_destination_marker: Option<String>,
) -> ParsedCaptureItemOutcome<'a> {
    ParsedCaptureItemOutcome {
        index: item.index,
        start: item.start,
        end: item.end,
        line_start: item.line_start,
        line_end: item.line_end,
        parsed,
        declarations,
        local_destination_marker,
        list: item.list.clone(),
        fanout: None,
    }
}

/// One small lexer for whole-item Pomodoro session operators: one sign
/// resizes, two identical signs shift, and the ASCII-digit count is
/// optional. Returns the operator, the digit text, and the token length in
/// bytes, or `None` when `text` does not start with an operator token.
///
/// A token is a sign run of exactly `+`, `-`, `++`, or `--` followed by
/// zero or more ASCII digits. Longer or mixed runs (`+++`, `---`, `+-`,
/// `-+3`) are not tokens, so they stay ordinary prose.
pub(crate) fn session_operator_token(
    text: &str,
) -> Option<(SessionOperator, &str, usize)> {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && text.starts_with("++") {
        if bytes
            .get(2)
            .is_some_and(|byte| *byte == b'+' || *byte == b'-')
        {
            return None;
        }
        let mut len = 2;
        while len < bytes.len() && bytes[len].is_ascii_digit() {
            len += 1;
        }
        return Some((
            SessionOperator::Shift { later: true },
            &text[2..len],
            len,
        ));
    }
    if bytes.len() >= 2 && text.starts_with("--") {
        if bytes
            .get(2)
            .is_some_and(|byte| *byte == b'+' || *byte == b'-')
        {
            return None;
        }
        let mut len = 2;
        while len < bytes.len() && bytes[len].is_ascii_digit() {
            len += 1;
        }
        return Some((
            SessionOperator::Shift { later: false },
            &text[2..len],
            len,
        ));
    }
    if bytes
        .first()
        .is_some_and(|byte| *byte == b'+' || *byte == b'-')
    {
        if bytes
            .get(1)
            .is_some_and(|byte| *byte == b'+' || *byte == b'-')
        {
            return None;
        }
        let plus = bytes[0] == b'+';
        let mut len = 1;
        while len < bytes.len() && bytes[len].is_ascii_digit() {
            len += 1;
        }
        return Some((SessionOperator::Resize { plus }, &text[1..len], len));
    }
    None
}

/// Byte length of a past unquoted name part: ends at whitespace, `!`,
/// `=`, `@`, or `~`. Unlike [`start_name_extent`], `!` and `=` also end
/// the name so `x=fix!2` keeps `fix` as the name and `!2` as the glued
/// suffix.
pub(crate) fn past_name_extent(text: &str) -> usize {
    text.find(|character: char| {
        character.is_ascii_whitespace()
            || character == '!'
            || character == '='
            || character == '@'
            || character == '~'
    })
    .unwrap_or(text.len())
}

/// Byte length of the `x=` past token at the start of `text`, including a
/// spaced exact-name literal through its closing quote plus glued count,
/// `!`, and `=X` suffixes (a retired `@D` stays claimed so it teaches its
/// rewrite). Returns `None` when `text` does not start with lowercase `x=`.
/// Otherwise claims the token up to whitespace (or through the literal),
/// even when malformed, so every `x=` prefix becomes a past token instead
/// of prose.
pub(crate) fn past_token_len(text: &str) -> Option<usize> {
    if !text.starts_with("x=") {
        return None;
    }
    let first_len = text
        .split_whitespace()
        .next()
        .map(str::len)
        .unwrap_or(text.len());
    let first = &text[..first_len.min(text.len())];
    if let Some(hash_pos) = first.find('#') {
        let after_hash_in_first = &first[hash_pos + 1..];
        if opens_exact_name(after_hash_in_first) {
            let after_hash_full = &text[hash_pos + 1..];
            if let Some(lex) = lex_exact_name_after_hash(
                after_hash_full,
                after_hash_full.len(),
            ) {
                let literal_end = hash_pos + 1 + lex.literal_len;
                let after_literal = &text[literal_end..];
                let suffix_len = after_literal
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(after_literal.len());
                return Some(literal_end + suffix_len);
            }
        }
    }
    Some(first_len)
}

/// A whole-item session token: either a close (a bare `x`, or a retired
/// `=x`/`=*`/`=!` spelling that teaches it), a split (`=/` plus an
/// optional bare base plus `#name`/`#"Literal"` selectors), a past
/// (`x=` plus its `E` part, optional repair `!`, and optional `=X` close
/// part), or a start (`=` plus an `<X>`-shaped suffix and optional `#name`
/// or bare `name` part).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EqualsToken {
    /// A whole-item `=/` Pomodoro split: `base` is the optional bare base
    /// name after `=/`, `selectors` are the ordered `#type` parts in typed
    /// order, and `len` is the token's byte length including the sigil.
    Split {
        base: Option<String>,
        selectors: Vec<PomodoroSplitSelector>,
        len: usize,
    },
    /// A whole-item `=*` Pomodoro merge: `src` is the optional bare or
    /// quoted source after `=*`, `dests` are the ordered `#name` parts,
    /// and `len` is the token's byte length including the sigil.
    Merge {
        src: Option<String>,
        dests: Vec<PomodoroSplitSelector>,
        len: usize,
    },
    /// A leading bare lowercase `x`, one of its claimed selection/hash near
    /// misses, or a retired `=x`/`=X`/`=*`/`=!` spelling. The retired
    /// spellings stay claimed so they fail with a teaching error instead of
    /// becoming a task.
    Close,
    /// A leading lowercase `x=` past token. `len` is the token's byte length
    /// including `x=`, the `E` part, an optional repair `!`, and an optional
    /// second `=` plus its close selection. The length runs through a quoted
    /// exact-name literal's closing quote (spaces inside included) plus any
    /// glued count, `!`, and `=X` suffixes. Every `x=` prefix is claimed,
    /// valid or not, so the whole-item parser reports `invalid_pomodoro_past`
    /// instead of falling through to prose. Detailed `E` validation lives in
    /// the shared past lexer used by both execution and editor adapters.
    Past { len: usize },
    /// `=` plus a leading timing, an optional `#name` or bare name, an optional
    /// trailing timing for bare/literal names, and an optional `~<K>` drop.
    /// `suffix` excludes the sigil (the leading `<X>`), `timing` records a
    /// trailing timing or a retired `@` timing, `name_spelling` records Hash
    /// vs Bare, `drop` holds the `~` offset and text, and `len` is the token's
    /// byte length including every claimed part. A bare name's trailing digit
    /// run is timing; a `#name` keeps its digits as name bytes. The `@` field is
    /// retained only so the parser can issue a teaching error.
    /// `doubled` is true when the token used the doubled `==` sigil, which
    /// is now retired. A name ends at the first ASCII whitespace, `~`, or
    /// `@`. A `#"NAME"` / `#“NAME”` exact-name literal instead runs through
    /// its closing quote (spaces inside included); `name_is_literal` is
    /// true then and `name` holds the canonical name (or the decoded text
    /// when it names nothing valid).
    Start {
        suffix: String,
        counted: bool,
        len: usize,
        name: Option<String>,
        name_spelling: Option<NameSpelling>,
        name_is_literal: bool,
        drop: Option<(usize, String)>,
        timing: Option<(usize, String)>,
        doubled: bool,
    },
}

/// Whether the text after a leading `=` is itself a claimed retired
/// whole-item close token (`=x`, `=x<N>…`, `=x#…`, `=*…`, `=!…`): only then
/// does a `==`-prefixed token become the retired `==x` close error. Other
/// doubled starts stay ordinary prose unless their token claims its item,
/// which protects Obsidian `==highlight==` prose.
fn double_close_tail_is_claimed(after_first: &str) -> bool {
    let Some(first) = after_first.split_whitespace().next() else {
        return false;
    };
    !first.starts_with("==")
        && retired_whole_item_close_rewrite(first).is_some()
}

/// Byte length of a plain `=/` split `#name` part: ends at whitespace,
/// `#`, `~`, or `@`, so adjacent `#` selectors never swallow into one
/// name. Empty when the selector has no text (a trailing or doubled `#`).
fn split_selector_extent(after_hash: &str) -> usize {
    after_hash
        .find(|character: char| {
            character.is_ascii_whitespace()
                || character == '#'
                || character == '~'
                || character == '@'
        })
        .unwrap_or(after_hash.len())
}

/// Lex the text after `=/` (the `/` already stripped) into an optional bare
/// base plus ordered `#name`/`#"Literal"` selectors. `sigil_len` is 1 for
/// the single `=` sigil. The returned length includes the sigil, the slash,
/// the base, and every `#` part (including a trailing incomplete `#` or
/// literal extent). Malformed or incomplete selectors are kept as empty or
/// partial entries so the whole-item parser can teach precisely instead of
/// falling through as a task.
fn split_base_len(after_slash: &str) -> Option<usize> {
    let end = after_slash
        .find(|character: char| {
            character.is_ascii_whitespace()
                || character == '#'
                || character == '~'
                || character == '@'
        })
        .unwrap_or(after_slash.len());
    if end == 0 {
        return None;
    }
    let candidate = &after_slash[..end];
    (candidate
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && is_pomodoro_selector_component(candidate)
        && close_after_eq_parts(candidate).is_none())
    .then_some(end)
}

fn lex_split_after_slash(
    after_slash: &str,
    sigil_len: usize,
) -> (Option<String>, Vec<PomodoroSplitSelector>, usize) {
    let mut token_len = sigil_len + 1;
    let mut base: Option<String> = None;
    let mut pos = 0;
    if let Some(name_len) = split_base_len(after_slash) {
        base = Some(after_slash[..name_len].to_string());
        pos += name_len;
        token_len += name_len;
    }
    let mut selectors = Vec::new();
    let bytes_len = after_slash.len();
    while pos < bytes_len && after_slash.as_bytes()[pos] == b'#' {
        let after_hash = &after_slash[pos + 1..];
        if after_hash.is_empty() {
            selectors.push(PomodoroSplitSelector {
                text: String::new(),
                literal: false,
            });
            token_len += 1;
            break;
        }
        if opens_exact_name(after_hash)
            && let Some(lex) =
                lex_exact_name_after_hash(after_hash, after_hash.len())
        {
            if lex.complete {
                selectors.push(PomodoroSplitSelector {
                    text: canonicalize_exact_name(&lex.decoded)
                        .unwrap_or(lex.decoded),
                    literal: true,
                });
                token_len += 1 + lex.literal_len;
                pos += 1 + lex.literal_len;
            } else {
                selectors.push(PomodoroSplitSelector {
                    text: String::new(),
                    literal: true,
                });
                token_len += 1 + lex.literal_len;
                pos += 1 + lex.literal_len;
            }
            continue;
        }
        let name_len = split_selector_extent(after_hash);
        if name_len == 0 {
            selectors.push(PomodoroSplitSelector {
                text: String::new(),
                literal: false,
            });
            token_len += 1;
            pos += 1;
            continue;
        }
        selectors.push(PomodoroSplitSelector {
            text: after_hash[..name_len].to_string(),
            literal: false,
        });
        token_len += 1 + name_len;
        pos += 1 + name_len;
    }
    (base, selectors, token_len)
}

/// Whether the text after `=*` is a merge (letter, `#`, quote, or empty)
/// rather than a retired close (`=*1`, `=*!2`, `=**`, `=*@`, `=*~`, `=*,`).
fn merge_star_rest_is_merge(after_star: &str) -> bool {
    after_star.is_empty()
        || after_star.starts_with('“')
        || matches!(
            after_star.as_bytes().first(),
            Some(byte) if byte.is_ascii_alphabetic() || *byte == b'#' || *byte == b'"'
        )
}

/// Lex the text after `=*` (the `*` already stripped) into an optional
/// source plus ordered `#dest` selectors. Quoted sources (`=*"NAME"#fix`)
/// run through the exact-name lexer. `sigil_len` is 1 for the single `=`
/// sigil. The returned length includes `=*`, the source, and every `#`
/// part.
fn lex_merge_after_star(
    after_star: &str,
    sigil_len: usize,
) -> (Option<String>, Vec<PomodoroSplitSelector>, usize) {
    let mut token_len = sigil_len + 1;
    let mut src: Option<String> = None;
    let mut pos = 0;
    if opens_exact_name(after_star)
        && let Some(lex) =
            lex_exact_name_after_hash(after_star, after_star.len())
    {
        if lex.complete {
            src = Some(
                canonicalize_exact_name(&lex.decoded).unwrap_or(lex.decoded),
            );
        } else {
            src = Some(String::new());
        }
        pos += lex.literal_len;
        token_len += lex.literal_len;
    } else if let Some(name_len) = split_base_len(after_star) {
        src = Some(after_star[..name_len].to_string());
        pos += name_len;
        token_len += name_len;
    }
    let mut dests = Vec::new();
    let bytes_len = after_star.len();
    while pos < bytes_len && after_star.as_bytes()[pos] == b'#' {
        let after_hash = &after_star[pos + 1..];
        if after_hash.is_empty() {
            dests.push(PomodoroSplitSelector {
                text: String::new(),
                literal: false,
            });
            token_len += 1;
            break;
        }
        if opens_exact_name(after_hash)
            && let Some(lex) =
                lex_exact_name_after_hash(after_hash, after_hash.len())
        {
            if lex.complete {
                dests.push(PomodoroSplitSelector {
                    text: canonicalize_exact_name(&lex.decoded)
                        .unwrap_or(lex.decoded),
                    literal: true,
                });
                token_len += 1 + lex.literal_len;
                pos += 1 + lex.literal_len;
            } else {
                dests.push(PomodoroSplitSelector {
                    text: String::new(),
                    literal: true,
                });
                token_len += 1 + lex.literal_len;
                pos += 1 + lex.literal_len;
            }
            continue;
        }
        let name_len = split_selector_extent(after_hash);
        if name_len == 0 {
            dests.push(PomodoroSplitSelector {
                text: String::new(),
                literal: false,
            });
            token_len += 1;
            pos += 1;
            continue;
        }
        dests.push(PomodoroSplitSelector {
            text: after_hash[..name_len].to_string(),
            literal: false,
        });
        token_len += 1 + name_len;
        pos += 1 + name_len;
    }
    (src, dests, token_len)
}

/// Claim a bare lowercase close at the first whitespace-delimited token, or
/// lex the `=`-family token at the start of trimmed item text, mirroring
/// [`session_operator_token`]. Returns `None` for ordinary prose. A retired
/// `=x`/`=*`/`=!` close lexes as `Close` too, so it reports its teaching
/// error. A bare start token (`=`, `=-`) has an empty or digit-free suffix;
/// a counted token (`=3`, `=-2`, `=3-`, `=2-1`, `=0`) carries timing before
/// a name. Bare names start with a letter, contain no dash, and may carry a
/// trailing timing run of digits and `+` (`=bugs3`, `=fix2+`). Hash names
/// (`=#2fa`, `=3#deep-work`, `=#c++`) and exact-name literals take timing
/// before `#`; trailing digits belong to the hash name. `~<K>` may follow
/// the start name. The old
/// `@<X>` timing separator remains claimed so it can return a teaching
/// error. `len` covers every part.
pub(crate) fn session_equals_token(text: &str) -> Option<EqualsToken> {
    // Bare `x` closes only at the start of a whole-item token. Keep this
    // strict classifier ahead of the `=`-family lexer so starts and all
    // existing `=` spellings retain their current tokenization.
    let first = text.split_whitespace().next().unwrap_or(text);
    if !matches!(
        lex_close_prefix(first, ClosePrefixCase::WholeItem, 0),
        ClosePrefixOutcome::Prose
    ) || lex_equals_sized_close(first, 0).is_some()
    {
        return Some(EqualsToken::Close);
    }
    // Past `x=` claims every lowercase prefix at an item start or chain
    // token boundary, including malformed tokens, before merge and retired
    // handling. Never reparse `E` by prepending `=` and invoking this
    // function: that would allow start, merge, split, or retired-close
    // semantics. `X=3` and mid-body `Plan x=3` never reach here as `x=`.
    if let Some(len) = past_token_len(text) {
        return Some(EqualsToken::Past { len });
    }
    // Merge-shaped `=*` (letter, `#`, quote, or bare) claims the token
    // before retired close, so `=*build#fix` merges and `=*1` still
    // teaches `x*1`. `retired_whole_item_close_rewrite("=*")` stays Some
    // so `==*` remains the doubled-close teaching error.
    // Unlike other selectors, a quoted merge source can contain spaces
    // (`=*"DEEP WORK"`). Lex the full parent text so the exact-name lexer
    // can consume through its closing quote before the whole-item shape
    // check decides whether trailing text remains.
    let merge_text = text
        .strip_prefix("=*")
        .filter(|after_star| merge_star_rest_is_merge(after_star))
        .map(|_| text)
        .unwrap_or(first);
    if let Some(after_star) = merge_text.strip_prefix("=*")
        && merge_star_rest_is_merge(after_star)
    {
        let (src, dests, merge_len) = lex_merge_after_star(after_star, 1);
        return Some(EqualsToken::Merge {
            src,
            dests,
            len: merge_len,
        });
    }
    // Retired `=x`/`=X`/`=*`/`=!`/`=x#…` closes claim the token; other
    // `=x…` shapes (`=xx`, `=xmas`) fall through to start lexing.
    if retired_whole_item_close_rewrite(first).is_some() {
        return Some(EqualsToken::Close);
    }
    let rest = text.strip_prefix('=')?;
    // Keep lexing the retired doubled sigil so it remains claimed with the
    // same spans. Claimed starts fail below with a teaching error; close
    // near misses (`==x`, `==X1`, `==*`, `==!2`) keep their own message.
    let (rest, sigil_len, doubled) = match rest.strip_prefix('=') {
        Some(after_second) => {
            if double_close_tail_is_claimed(&text[1..]) {
                return Some(EqualsToken::Close);
            }
            (after_second, 2, true)
        }
        None => (rest, 1, false),
    };
    // A leading `=/` claims the whole-item split before generic
    // start/prose handling. A mid-body `=/` never reaches here because the
    // text does not start with `=`.
    if !doubled && let Some(after_slash) = rest.strip_prefix('/') {
        let (base, selectors, split_len) =
            lex_split_after_slash(after_slash, sigil_len);
        return Some(EqualsToken::Split {
            base,
            selectors,
            len: split_len,
        });
    }
    let len = start_timing_len(rest);
    let suffix = rest[..len].to_string();
    let mut token_len = len + sigil_len;
    let mut name: Option<String> = None;
    let mut name_spelling: Option<NameSpelling> = None;
    let mut name_is_literal = false;
    let mut drop: Option<(usize, String)> = None;
    let mut timing: Option<(usize, String)> = None;
    if rest.as_bytes().get(len) == Some(&b'#') {
        let after_hash = &rest[len + 1..];
        if opens_exact_name(after_hash)
            && let Some(lex) =
                lex_exact_name_after_hash(after_hash, after_hash.len())
        {
            // An exact-name literal: the token extent runs through the
            // closing quote. Unterminated is an incomplete editing state:
            // claim an empty name so the incomplete diagnostic wins, never
            // a shape error.
            name_is_literal = true;
            name_spelling = Some(NameSpelling::Hash);
            if lex.complete {
                name = Some(
                    canonicalize_exact_name(&lex.decoded)
                        .unwrap_or(lex.decoded),
                );
                token_len += 1 + lex.literal_len;
            } else {
                name = Some(String::new());
                token_len += 1 + lex.literal_len;
            }
        } else {
            let name_len = start_name_extent(after_hash);
            name = Some(after_hash[..name_len].to_string());
            name_spelling = Some(NameSpelling::Hash);
            token_len += 1 + name_len;
        }
        // Exact-name literals are unambiguous, but a suffix after their
        // closing quote is the retired timing-after-name spelling.
        if name_is_literal {
            let after_name = &rest[token_len - sigil_len..];
            let timing_len = start_timing_len(after_name);
            if timing_len > 0 {
                timing =
                    Some((token_len, after_name[..timing_len].to_string()));
                token_len += timing_len;
            }
        }
    } else if (!doubled || !suffix.is_empty())
        && let Some(name_len) = bare_start_name_len(&rest[len..])
    {
        let name_start = len;
        name = Some(rest[name_start..name_start + name_len].to_string());
        name_spelling = Some(NameSpelling::Bare);
        token_len += name_len;
        let after_name = &rest[name_start + name_len..];
        let trailing_len = start_timing_len(after_name);
        if trailing_len > 0 {
            timing = Some((token_len, after_name[..trailing_len].to_string()));
            token_len += trailing_len;
        }
    } else if suffix.is_empty()
        && let Some(after_x) = rest[len..]
            .strip_prefix('x')
            .or_else(|| rest[len..].strip_prefix('X'))
        && after_x.starts_with('+')
    {
        // Claim `=x+` so it is a start near-miss, never a session named
        // `X`/`X+` and never silent prose.
        let trailing_len = start_timing_len(after_x);
        if trailing_len > 0 {
            timing = Some((token_len + 1, after_x[..trailing_len].to_string()));
            token_len += 1 + trailing_len;
        }
    }
    // Only `~<K>` remains in the grammar. Keep the old `@<X>` shape claimed
    // as a retired spelling, including after a drop list.
    let mut rest_pos = token_len - sigil_len;
    if rest.as_bytes().get(rest_pos) == Some(&b'~') {
        let after_tilde = &rest[rest_pos + 1..];
        let drop_len = after_tilde
            .find(|character: char| {
                character.is_ascii_whitespace() || character == '@'
            })
            .unwrap_or(after_tilde.len());
        drop = Some((token_len, after_tilde[..drop_len].to_string()));
        token_len += 1 + drop_len;
        rest_pos += 1 + drop_len;
    }
    if rest.as_bytes().get(rest_pos) == Some(&b'@') {
        let after_at = &rest[rest_pos + 1..];
        let timing_len = after_at
            .find(|character: char| {
                character.is_ascii_whitespace() || character == '~'
            })
            .unwrap_or(after_at.len());
        // A real trailing X was already recorded above. Preserve the @ part
        // as the diagnostic timing when present; it is always retired.
        timing = Some((token_len, after_at[..timing_len].to_string()));
        token_len += 1 + timing_len;
        rest_pos += 1 + timing_len;
        if rest.as_bytes().get(rest_pos) == Some(&b'~') && drop.is_none() {
            let after_tilde = &rest[rest_pos + 1..];
            let drop_len = after_tilde
                .find(|character: char| character.is_ascii_whitespace())
                .unwrap_or(after_tilde.len());
            drop = Some((token_len, after_tilde[..drop_len].to_string()));
            token_len += 1 + drop_len;
        }
    }
    // A doubled start is retired as one complete token. Preserve the old
    // hash-name timing suffix (`==#bugs=3`) in its teaching range so the
    // diagnostic claims the whole spelling instead of leaving `=3` behind.
    if doubled
        && timing.is_none()
        && rest.as_bytes().get(rest_pos) == Some(&b'=')
    {
        let after_equals = &rest[rest_pos + 1..];
        let trailing_len = start_timing_len(after_equals);
        if trailing_len > 0 {
            timing =
                Some((token_len, after_equals[..trailing_len].to_string()));
            token_len += 1 + trailing_len;
        }
    }
    let effective = if let Some((_, text)) = timing.as_ref() {
        text.clone()
    } else {
        suffix.clone()
    };
    // `counted` reflects the effective `<X>`.
    let counted = effective.bytes().any(|byte| byte.is_ascii_digit());
    Some(EqualsToken::Start {
        suffix,
        counted,
        len: token_len,
        name,
        name_spelling,
        name_is_literal,
        drop,
        timing,
        doubled,
    })
}

/// Byte length of the timing grammar `[0-9]*([-+][0-9]*)?`, allowing a lone
/// sign as the useful incomplete editing state. Further glued sign-and-digit
/// groups are claimed as one near miss for the parser's two-sign diagnostic.
pub(crate) fn start_timing_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut len = 0;
    while len < bytes.len() && bytes[len].is_ascii_digit() {
        len += 1;
    }
    if matches!(bytes.get(len), Some(b'-' | b'+')) {
        loop {
            len += 1;
            while len < bytes.len() && bytes[len].is_ascii_digit() {
                len += 1;
            }
            if !matches!(bytes.get(len), Some(b'-' | b'+')) {
                break;
            }
        }
    }
    len
}

/// Absolute byte offset of a named start's name inside the token: after
/// `=<X>#` for Hash, after `=<X>` for Bare.
pub(crate) fn named_start_name_offset(
    suffix_len: usize,
    spelling: NameSpelling,
) -> usize {
    let prefix = 1 + suffix_len;
    match spelling {
        NameSpelling::Hash => prefix + 1,
        NameSpelling::Bare => prefix,
    }
}

/// The effective `<X>` timing text: the `@` text when a timing part was
/// typed, otherwise the leading suffix.
pub(crate) fn effective_start_timing(
    suffix: &str,
    timing: &Option<(usize, String)>,
) -> String {
    timing
        .as_ref()
        .map(|(_, text)| text.clone())
        .unwrap_or_else(|| suffix.to_string())
}

/// Whether a whitespace-separated token can take part in a same-line
/// session-operator chain. A token qualifies exactly when the whole-item
/// session parsers would claim it as a standalone one-line item: either
/// [`parse_pomodoro_equals_item`] or [`parse_pomodoro_adjust_item`] returns
/// something other than `Ok(None)` for it. "Claimed" therefore includes
/// both valid tokens and near misses (zero magnitudes, overflows, counted
/// tokens with extra text, selection-shaped close fragments), so a broken
/// token inside a chain gets its own precise family diagnostic on its own
/// range instead of a vague shape error. A same-line chain has already been
/// split into single-token items upstream in `draft.rs`, so these parsers
/// only ever see exact single-token items.
/// [`parse_pomodoro_equals_item`]: parse_pomodoro_equals_item
/// [`parse_pomodoro_adjust_item`]: parse_pomodoro_adjust_item
pub(super) fn is_session_chain_token(token: &str) -> bool {
    if let Some((_, digits, len)) = session_operator_token(token) {
        return len == token.len() || !digits.is_empty();
    }
    match session_equals_token(token) {
        Some(EqualsToken::Start {
            counted,
            len,
            name,
            drop,
            timing,
            ..
        }) => {
            if name.is_some() || drop.is_some() || timing.is_some() {
                return true;
            }
            len == token.len() || counted
        }
        Some(EqualsToken::Split { len, .. }) => len == token.len(),
        Some(EqualsToken::Merge { len, .. }) => len == token.len(),
        Some(EqualsToken::Past { len }) => len == token.len(),
        Some(EqualsToken::Close) => {
            // A `==`-prefixed close tail (`==x`, `==X1`, `==*`, `==!2`) is
            // a claimed teaching near miss, so it chains like any other
            // claimed token and reports its own diagnostic per item.
            token.starts_with("==")
                || is_plain_whole_item_close(token)
                || whole_item_close_after_x(token).is_some()
                || is_close_hash_token(token)
                || is_sized_whole_item_close_shape(token)
                || lex_equals_sized_close(token, 0).is_some()
                || retired_whole_item_close_rewrite(token).is_some()
        }
        None => false,
    }
}

/// An operator-only body beside a Pomodoro link start, with the original
/// source range for editor diagnostics.
pub(super) struct PomodoroLinkOperatorBodyError {
    pub(super) message: String,
    pub(super) range: (usize, usize),
}

/// Parse a link marker through the established route/link parsers and return
/// its timing and name components. The original marker text stays available
/// to the composer so quoted names, capitalization, and delimiters survive.
fn pomodoro_link_start_parts(
    marker: &str,
) -> Option<(String, Option<String>, bool)> {
    if marker.starts_with('^') {
        let (_, parts) = parse_caret_link_token(marker).ok()?;
        return Some((
            parts.start?.raw,
            parts.pomodoro_name,
            parts.pomodoro_name_is_literal,
        ));
    }
    let route = parse_terminal_route_token(marker).ok()??;
    let CaptureKind::Pomodoro {
        pomodoro_name,
        pomodoro_name_is_literal,
        start: Some(start),
        ..
    } = route.kind
    else {
        return None;
    };
    Some((start.raw, pomodoro_name, pomodoro_name_is_literal))
}

/// Add a later offset to a parsed link's existing unsigned start while
/// retaining the exact route, block ID, name spelling, and literal bytes.
fn folded_link_later_start(
    marker: &str,
    start_raw: &str,
    name: Option<&str>,
    name_is_literal: bool,
    count: &str,
) -> Option<String> {
    if start_raw.bytes().any(|byte| matches!(byte, b'+' | b'-')) {
        return None;
    }
    let equals = link_start_equals_offset(marker, name_is_literal)?;
    let after_equals = marker.get(equals + 1..)?;
    let later = format!("+{count}");
    let insert = if let Some(name) = name {
        if name_is_literal {
            if marker.get(..equals)?.contains('#') {
                marker.len()
            } else {
                if !after_equals.starts_with(start_raw) {
                    return None;
                }
                let after_timing = after_equals.get(start_raw.len()..)?;
                if !after_timing.starts_with('#') {
                    return None;
                }
                equals + 1 + start_raw.len()
            }
        } else if can_spell_bare(name)
            && let Some(name_len) = bare_start_name_len(after_equals)
        {
            // Bare names place their duration and offset after the name.
            if after_equals.get(name_len..)? != start_raw {
                return None;
            }
            marker.len()
        } else if after_equals.starts_with(start_raw)
            && after_equals.get(start_raw.len()..)?.starts_with('#')
        {
            equals + 1 + start_raw.len()
        } else {
            // A name before the `=` has no name bytes after the timing.
            marker.len()
        }
    } else {
        marker.len()
    };
    let mut folded = marker.to_string();
    folded.insert_str(insert, &later);
    Some(folded)
}

/// Find the timing separator without mistaking an equals byte inside an
/// exact-name literal for the marker's suffix separator.
fn link_start_equals_offset(
    marker: &str,
    name_is_literal: bool,
) -> Option<usize> {
    if !name_is_literal {
        return marker.find('=');
    }
    let hash = marker.find('#')?;
    let lex = lex_exact_name_after_hash(
        marker.get(hash + 1..)?,
        marker.len().saturating_sub(hash + 1),
    )?;
    if !lex.complete {
        return None;
    }
    if let Some(equals) = marker.get(..hash)?.rfind('=') {
        Some(equals)
    } else {
        let name_end = hash + 1 + lex.literal_len;
        marker
            .get(name_end..)?
            .find('=')
            .map(|offset| name_end + offset)
    }
}

/// Shared operator-only body diagnostic for execution and editor parsing.
/// It accepts only nonempty bodies made entirely of complete session-chain
/// tokens; prose remains ordinary task text.
pub(super) fn pomodoro_link_operator_body_diagnostic(
    parent_text: &str,
    marker_text: &str,
    body_tokens: &[Token<'_>],
) -> Option<PomodoroLinkOperatorBodyError> {
    if body_tokens.is_empty()
        || !body_tokens
            .iter()
            .all(|token| is_session_chain_token(token.text))
    {
        return None;
    }
    let (start_raw, name, name_is_literal) =
        pomodoro_link_start_parts(marker_text)?;
    let range = (body_tokens.first()?.start, body_tokens.last()?.end);
    let folded = if body_tokens.len() == 1 {
        let token = body_tokens[0].text;
        session_operator_token(token).and_then(|(operator, digits, len)| {
            let SessionOperator::Shift { later: true } = operator else {
                return None;
            };
            if len != token.len()
                || (!digits.is_empty()
                    && digits.parse::<u64>().ok().filter(|n| *n > 0).is_none())
            {
                return None;
            }
            folded_link_later_start(
                marker_text,
                &start_raw,
                name.as_deref(),
                name_is_literal,
                digits,
            )
            .map(|spelling| {
                (
                    spelling,
                    if digits.is_empty() {
                        1
                    } else {
                        digits.parse::<u64>().ok().unwrap_or(0)
                    },
                )
            })
        })
    } else {
        None
    };
    let message = match folded {
        Some((spelling, units)) => format!(
            "session operators beside a Pomodoro link start are not task text; write `{spelling}` to link and start {} minutes later, or put the shift on its own capture item",
            units.saturating_mul(5),
        ),
        None => format!(
            "session operators beside a Pomodoro link start are not task text; keep the link start as one item and put each operator on its own capture item (from `{parent_text}`)"
        ),
    };
    Some(PomodoroLinkOperatorBodyError { message, range })
}

/// Execution-facing wrapper for paths that already resolved the route and
/// body but do not retain their original token spans.
pub(super) fn pomodoro_link_operator_body_error(
    parent_text: &str,
    body: &str,
    marker_text: &str,
) -> Option<String> {
    let tokens: Vec<_> = tokenize_with_spans(body)
        .into_iter()
        .map(|token| Token {
            text: token.text,
            start: token.start,
            end: token.end,
        })
        .collect();
    pomodoro_link_operator_body_diagnostic(parent_text, marker_text, &tokens)
        .map(|error| error.message)
}

/// Catch operator bodies before the whole-item shift parser claims a leading
/// `++N`. The parsed marker's complete token span is removed, so the same
/// rule works when the link appears on either side of the operator body.
pub(super) fn early_link_operator_body_diagnostic(
    parent_line: &ItemLine<'_>,
) -> Option<PomodoroLinkOperatorBodyError> {
    let mut tokens = tokenize_line_with_spans(&parent_line.raw);
    tokens = super::pomodoro_literal::merge_leading_literal_token(
        &parent_line.raw,
        tokens,
    );
    if tokens.len() < 2 {
        return None;
    }
    for (marker_index, marker) in tokens.iter().enumerate() {
        let Some(_) = pomodoro_link_start_parts(marker.text) else {
            continue;
        };
        let body_tokens: Vec<_> = tokens
            .iter()
            .enumerate()
            .filter_map(|(index, token)| {
                (index != marker_index).then_some(*token)
            })
            .collect();
        let parent_text = parent_line.raw.text.trim();
        if let Some(mut error) = pomodoro_link_operator_body_diagnostic(
            parent_text,
            marker.text,
            &body_tokens,
        ) {
            error.range.0 += parent_line.raw.start;
            error.range.1 += parent_line.raw.start;
            return Some(error);
        }
    }
    None
}

fn early_link_operator_body_error(
    parent_line: &ItemLine<'_>,
) -> Option<String> {
    early_link_operator_body_diagnostic(parent_line).map(|error| error.message)
}

/// Whether a whitespace-free token is a close-hash near miss: bare lowercase
/// `x` or a sized `Nx` immediately followed by `#`. The retired `=x#…`
/// spelling is a retired-form teaching error instead.
pub(super) fn is_close_hash_token(token: &str) -> bool {
    matches!(
        lex_close_prefix(token, ClosePrefixCase::WholeItem, 0),
        ClosePrefixOutcome::Error(error)
            if error.kind == ClosePrefixErrorKind::Hash
    )
}

/// Whether `token` is an adjust or shift operator (including claimed near
/// misses), so a following sized close may chain in front position.
pub(crate) fn is_adjust_or_shift_chain_token(token: &str) -> bool {
    match session_operator_token(token) {
        Some((_, digits, len)) => len == token.len() || !digits.is_empty(),
        None => false,
    }
}

/// Position-aware chain predicate: a sized whole-item close is an operator
/// only at index zero or after adjust/shift tokens.
pub(crate) fn is_session_chain_token_at(
    token: &str,
    index: usize,
    tokens: &[Token<'_>],
) -> bool {
    if is_sized_whole_item_close_shape(token) {
        let front = index == 0
            || tokens[..index]
                .iter()
                .all(|prev| is_adjust_or_shift_chain_token(prev.text));
        return front && is_session_chain_token(token);
    }
    is_session_chain_token(token)
}

/// Whether a close token is the plain whole-item `x`, with no selection
/// body.
pub(super) fn is_plain_whole_item_close(token: &str) -> bool {
    classify_whole_item_close(token).is_some_and(str::is_empty)
}

/// Whole-item session-operator grammar: one sign resizes, two signs shift.
///
/// Masking blanks `%s` / `%p` / `%z` so a counted operator plus extras
/// looks exact. Those leftovers are still extra text: refuse the family
/// shape instead of capturing the adjustment or shift.
fn refuse_adjust_task_directive_extras(
    item: &CaptureItem<'_>,
    parent_line: &ItemLine<'_>,
    occurrences: &[super::directive::DirectiveOccurrence],
) -> Result<(), String> {
    if !super::directive::line_has_task_occurrence(
        occurrences,
        parent_line.raw.start,
        parent_line.raw.end,
    ) {
        return Ok(());
    }
    let trimmed = parent_line.raw.text.trim();
    let Some((operator, digits, prefix_len)) = session_operator_token(trimmed)
    else {
        return Ok(());
    };
    let exact = trimmed.len() == prefix_len && item.lines.len() == 1;
    if exact && !digits.is_empty() {
        return Err(match operator {
            SessionOperator::Resize { .. } => {
                POMODORO_ADJUST_SHAPE_ERROR.to_string()
            }
            SessionOperator::Shift { .. } => {
                POMODORO_SHIFT_SHAPE_ERROR.to_string()
            }
        });
    }
    Ok(())
}

/// A same-line chain has already been split into single-token items
/// upstream in `draft.rs`, so this parser only ever sees an exact
/// single-token item here.
///
/// Returns `Ok(None)` when the item does not start with an operator token
/// and ordinary parsing should continue. Returns `Ok(Some(outcome))` for
/// an exact single-token operator (an omitted count means 1). Returns
/// `Err` for every operator-shaped near miss: a zero magnitude, an
/// overflow, a counted token with extra text, or a bare-or-counted token
/// with child lines. Near misses are never allowed to fall through as
/// ordinary tasks. A bare sign run followed by more text on the same line
/// (`- foo`, `++ plan`), a longer or mixed run (`+++`, `+-`), and any
/// mid-body token (`Plan ++3`, `C++`) stay ordinary prose.
pub(super) fn parse_pomodoro_adjust_item<'a>(
    item: &CaptureItem<'a>,
    parent_line: &ItemLine<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
) -> Result<Option<ParsedCaptureItemOutcome<'a>>, String> {
    let parent_trimmed = parent_line.raw.text.trim();
    let Some((operator, digits, prefix_len)) =
        session_operator_token(parent_trimmed)
    else {
        return Ok(None);
    };
    let exact = parent_trimmed.len() == prefix_len && item.lines.len() == 1;
    if !exact {
        // A counted token claims the item even with extra text: `+5 more`,
        // `++3@work`, `--2 s:1`, `++3++`. A bare token claims only a child
        // line; bare text on the same line (`- foo`, `-- aside`) stays
        // prose.
        if !digits.is_empty() {
            return Err(match operator {
                SessionOperator::Resize { .. } => {
                    POMODORO_ADJUST_SHAPE_ERROR.to_string()
                }
                SessionOperator::Shift { .. } => {
                    POMODORO_SHIFT_SHAPE_ERROR.to_string()
                }
            });
        }
        if parent_trimmed.len() == prefix_len && item.lines.len() > 1 {
            return Err(match operator {
                SessionOperator::Resize { .. } => {
                    POMODORO_ADJUST_SHAPE_ERROR.to_string()
                }
                SessionOperator::Shift { .. } => {
                    POMODORO_SHIFT_SHAPE_ERROR.to_string()
                }
            });
        }
        return Ok(None);
    }
    let units = if digits.is_empty() {
        1
    } else {
        digits.parse::<u64>().map_err(|_| match operator {
            SessionOperator::Resize { .. } => {
                POMODORO_ADJUST_OVERFLOW_ERROR.to_string()
            }
            SessionOperator::Shift { .. } => {
                POMODORO_SHIFT_OVERFLOW_ERROR.to_string()
            }
        })?
    };
    if units == 0 {
        return Err(match operator {
            SessionOperator::Resize { .. } => {
                POMODORO_ADJUST_ZERO_ERROR.to_string()
            }
            SessionOperator::Shift { .. } => {
                POMODORO_SHIFT_ZERO_ERROR.to_string()
            }
        });
    }
    if forced_route.is_some() || forced_section.is_some() {
        return Err(match operator {
            SessionOperator::Resize { .. } => {
                POMODORO_ADJUST_FORCED_ERROR.to_string()
            }
            SessionOperator::Shift { .. } => {
                POMODORO_SHIFT_FORCED_ERROR.to_string()
            }
        });
    }
    let raw = parent_trimmed.to_string();
    let kind = match operator {
        SessionOperator::Resize { plus } => CaptureKind::PomodoroAdjust {
            spec: PomodoroAdjustSpec {
                raw: raw.clone(),
                plus,
                units,
            },
        },
        SessionOperator::Shift { later } => CaptureKind::PomodoroShift {
            spec: PomodoroShiftSpec {
                raw: raw.clone(),
                later,
                units,
            },
        },
    };
    Ok(Some(parsed_capture_item_outcome(
        item,
        ParsedCaptureText {
            body: raw,
            clip: None,
            route: None,
            kind,
            scheduled_offset: None,
            priority_level: None,
            fresh: None,
            task_tags: Vec::new(),
            snooze: None,
            sub_bullets: Vec::new(),
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            type_marker: None,
            merge_in: None,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        },
        Vec::new(),
        None,
    )))
}

/// A named start token's own error, in E1/E3/E2/overflow order. `None`
/// when the token itself is well-formed (callers then report E4 for extra
/// text or accept the exact token). `token` is the token without its
/// `~<K>` drop and `@<X>` timing parts; `drop_text`/`timing_text` keep the
/// typed parts in the order-error suggestion. Suggestions that rewrite the
/// typed token keep `spelling`.
fn named_token_error(
    token: &str,
    suffix: &str,
    name: &str,
    drop_text: Option<&str>,
    timing_text: Option<&str>,
    spelling: NameSpelling,
    is_literal: bool,
) -> Option<String> {
    if name.is_empty() {
        return Some(pomodoro_named_start_incomplete_error(token));
    }
    if is_literal {
        // A literal's spaces are the point: validate the canonical name,
        // never the slug charset.
        if canonicalize_exact_name(name).is_none() {
            return Some(pomodoro_named_start_name_error(name, token));
        }
    } else if spelling == NameSpelling::Hash
        && can_spell_bare(name)
        && timing_text.is_none()
    {
        let drop_suffix =
            drop_text.map(|text| format!("~{text}")).unwrap_or_default();
        let suggestion = format!("={suffix}{name}{drop_suffix}");
        let typed = format!("{token}{drop_suffix}");
        return Some(retired_start_spelling_error(
            &typed,
            "`#` is only for names a bare start cannot spell",
            &suggestion,
        ));
    } else if !is_pomodoro_selector_component(name) {
        return Some(pomodoro_named_start_name_error(name, token));
    }
    let effective = timing_text.unwrap_or(suffix);
    if spelling == NameSpelling::Bare
        && let Some(trailing) = timing_text
        && let Some(message) =
            doubled_plus_start_error(&format!("{token}{trailing}"), name)
    {
        return Some(message);
    }
    if let Err(message) = parse_pomodoro_start_suffix(effective) {
        if message.contains("`+0` moves nothing") {
            return named_zero_timing_error(
                token,
                suffix,
                timing_text,
                spelling,
            );
        }
        if message.contains("takes one offset")
            && let Some(error) = named_multiple_offsets_error(
                token,
                suffix,
                timing_text,
                spelling,
            )
        {
            return Some(error);
        }
        return Some(message);
    }
    None
}

/// Three-way teaching error for a bare name followed by two `+` (`=c++`,
/// `=fix++`, `=fix2++`, `=c++3`). Suggestions come from the typed token:
/// drop one `+`, put a space before the `++`, or prefix `#`.
pub(super) fn doubled_plus_start_error(
    token: &str,
    name: &str,
) -> Option<String> {
    let idx = token.rfind("++")?;
    let after_equals = token.rfind('=')? + 1;
    if idx <= after_equals {
        return None;
    }
    let trailing = &token[idx..];
    if trailing.contains('-')
        || !trailing
            .bytes()
            .all(|byte| byte == b'+' || byte.is_ascii_digit())
    {
        return None;
    }
    let drop = format!("{}+{}", &token[..idx], &token[idx + 2..]);
    let spaced = format!("{} ++{}", &token[..idx], &token[idx + 2..]);
    let hashed =
        format!("{}=#{}", &token[..after_equals - 1], &token[after_equals..]);
    let display_name = name.to_ascii_uppercase();
    let hash_name = token[after_equals..].to_ascii_uppercase();
    let later_digits = &token[idx + 2..];
    let digit_len = later_digits.bytes().take_while(u8::is_ascii_digit).count();
    let later_units = if digit_len == 0 {
        1
    } else {
        later_digits[..digit_len].parse::<u64>().unwrap_or(1).max(1)
    };
    Some(format!(
        "`{token}` ends in two `+`: `{drop}` starts {display_name} {} minutes later, `{spaced}` starts it and then shifts it later, and `{hashed}` names a Pomodoro `{hash_name}`",
        later_units.saturating_mul(5),
    ))
}

fn strip_zero_later_offset(effective: &str) -> Option<&str> {
    let duration_end = effective.bytes().take_while(u8::is_ascii_digit).count();
    let offset = &effective[duration_end..];
    (offset.starts_with('+')
        && offset.len() > 1
        && offset[1..].bytes().all(|byte| byte == b'0'))
    .then_some(&effective[..duration_end])
}

fn replace_timing_range(
    typed: &str,
    raw_timing: &str,
    start: usize,
    replacement: &str,
) -> Option<String> {
    let end = start.checked_add(raw_timing.len())?;
    Some(format!(
        "{}{}{}",
        typed.get(..start)?,
        replacement,
        typed.get(end..)?
    ))
}

/// Preserve the full authored token, including exact-name quote delimiters,
/// when teaching a named `+00` or other all-zero later count.
pub(super) fn named_zero_timing_error_for_range(
    typed: &str,
    raw_timing: &str,
    start: usize,
) -> Option<String> {
    let stripped = strip_zero_later_offset(raw_timing)?;
    let later = if stripped.is_empty() {
        "+".to_string()
    } else {
        format!("{stripped}+")
    };
    let drop = replace_timing_range(typed, raw_timing, start, stripped)?;
    let later = replace_timing_range(typed, raw_timing, start, &later)?;
    Some(format!(
        "`+0` moves nothing: drop it (`{drop}`), or write `{later}` to start 5 minutes later"
    ))
}

pub(super) fn named_zero_timing_error(
    token: &str,
    suffix: &str,
    timing_text: Option<&str>,
    spelling: NameSpelling,
) -> Option<String> {
    let raw_timing = timing_text.unwrap_or(suffix);
    let (typed, start) =
        if timing_text.is_some() && spelling == NameSpelling::Bare {
            (format!("{token}{raw_timing}"), token.len())
        } else {
            (token.to_string(), 1)
        };
    named_zero_timing_error_for_range(&typed, raw_timing, start)
}

/// Return the first two legal one-offset readings of a token that contains
/// multiple signs. Missing counts teach one unit; typed counts stay intact.
pub(super) fn multiple_offset_alternatives(
    raw: &str,
) -> Option<(String, String)> {
    let duration_end = raw.bytes().take_while(u8::is_ascii_digit).count();
    let duration = &raw[..duration_end];
    let offsets = &raw[duration_end..];
    let mut alternatives = Vec::new();
    let mut cursor = 0;
    while cursor < offsets.len() {
        let sign = *offsets.as_bytes().get(cursor)? as char;
        if !matches!(sign, '-' | '+') {
            return None;
        }
        cursor += 1;
        let digits_start = cursor;
        while cursor < offsets.len()
            && offsets.as_bytes()[cursor].is_ascii_digit()
        {
            cursor += 1;
        }
        let units = if digits_start == cursor {
            "1"
        } else {
            &offsets[digits_start..cursor]
        };
        alternatives.push((sign, units.to_string()));
    }
    if alternatives.len() < 2 {
        return None;
    }
    if alternatives[0].0 == alternatives[1].0 {
        alternatives[1].0 = if alternatives[0].0 == '-' { '+' } else { '-' };
    }
    Some((
        format!("{duration}{}{}", alternatives[0].0, alternatives[0].1),
        format!("{duration}{}{}", alternatives[1].0, alternatives[1].1),
    ))
}

/// Named counterpart to the unnamed multiple-offset diagnostic. `token`
/// retains the exact typed name spelling; trailing bare timing is supplied
/// separately by `timing_text` and appended after that name.
pub(super) fn named_multiple_offsets_error(
    token: &str,
    suffix: &str,
    timing_text: Option<&str>,
    spelling: NameSpelling,
) -> Option<String> {
    let raw_timing = timing_text.unwrap_or(suffix);
    let typed = if timing_text.is_some() {
        format!("{token}{raw_timing}")
    } else {
        token.to_string()
    };
    let start = if timing_text.is_some() && spelling == NameSpelling::Bare {
        token.len()
    } else {
        1
    };
    multiple_offsets_error_for_range(&typed, raw_timing, start)
}

pub(super) fn multiple_offsets_error_for_range(
    typed: &str,
    raw_timing: &str,
    start: usize,
) -> Option<String> {
    let (first, second) = multiple_offset_alternatives(raw_timing)?;
    let end = start.checked_add(raw_timing.len())?;
    let prefix = typed.get(..start)?;
    let suffix = typed.get(end..)?;
    let first_token = format!("{prefix}{first}{suffix}");
    let second_token = format!("{prefix}{second}{suffix}");
    Some(format!(
        "`{typed}` takes one offset: `-` starts earlier, `+` starts later (`{first_token}` or `{second_token}`)"
    ))
}

/// `=x+` / `@r:id=x+`: close-shaped `x` with trailing plus is never a
/// start of `X` or `X+`.
pub(super) fn close_shaped_plus_start_error(token: &str) -> Option<String> {
    let after_eq = match token.rfind('=') {
        Some(idx) => &token[idx + 1..],
        None => token,
    };
    let after_x = after_eq
        .strip_prefix('x')
        .or_else(|| after_eq.strip_prefix('X'))?;
    if !after_x.starts_with('+') {
        return None;
    }
    Some(format!(
        "`{token}` cannot start a Pomodoro named `X` or `X+`: `x` closes the running session, and `=#x+` names a Pomodoro `X+`"
    ))
}

/// Both-timings error for a named token with a leading `<X>` and an `@<X>`
/// part. `None` when not both. Wins over a retired `@` rewrite so leading
/// timing plus `@` offers both keep-one spellings.
pub(super) fn named_timing_twice_error(
    token: &str,
    suffix: &str,
    name: &str,
    timing_text: Option<&str>,
    drop_text: Option<&str>,
) -> Option<String> {
    let timing = timing_text?;
    if suffix.is_empty() {
        return None;
    }
    let drop_suffix = drop_text
        .filter(|text| !text.is_empty())
        .map(|text| format!("~{text}"))
        .unwrap_or_default();
    Some(start_timing_twice_error_with_drop(
        token,
        suffix,
        timing,
        name,
        &drop_suffix,
    ))
}

/// Retired `@X` start spelling. The typed name bytes are retained for exact
/// literals so the rewrite remains directly pasteable. Bare-spellable hash
/// names drop `#` (`=#fix@3` → `=fix3`); non-bare names take timing before
/// `#` (`=#deep-work@3` → `=3#deep-work`). A leading timing plus `@` yields
/// to [`named_timing_twice_error`].
pub(super) fn retired_at_start_error(
    token: &str,
    suffix: &str,
    name: Option<&str>,
    spelling: Option<NameSpelling>,
    is_literal: bool,
    drop_text: Option<&str>,
    timing: Option<&(usize, String)>,
) -> Option<String> {
    let (offset, raw_timing) = timing?;
    if token.as_bytes().get(*offset) != Some(&b'@') {
        return None;
    }
    if !suffix.is_empty() {
        return None;
    }
    let timing_text = if raw_timing.is_empty() {
        "3"
    } else {
        raw_timing
    };
    let drop_suffix = drop_text
        .filter(|text| !text.is_empty())
        .map(|text| format!("~{text}"))
        .unwrap_or_default();
    let suggestion = match (name, spelling) {
        (Some(_), Some(NameSpelling::Hash)) if is_literal => {
            let name_start =
                named_start_name_offset(suffix.len(), NameSpelling::Hash);
            let raw_name = token.get(name_start..*offset).unwrap_or_default();
            format!("={timing_text}#{raw_name}{drop_suffix}")
        }
        (Some(name), _) => {
            format!("{}{drop_suffix}", glued_named_start("", name, timing_text))
        }
        _ => format!("={timing_text}{drop_suffix}"),
    };
    Some(retired_start_spelling_error(
        token,
        "`@` no longer separates a name from its timing",
        &suggestion,
    ))
}

/// Extra `=<X>` after a named start (`=bugs=3`). Teaches the glued
/// spellings and never mentions `@` or a redundant `#`.
pub(super) fn second_equals_timing_error(
    parent_trimmed: &str,
    len: usize,
    name: &str,
    drop_text: Option<&str>,
) -> Option<String> {
    let extra = parent_trimmed.get(len..)?.trim_start();
    let after = extra.strip_prefix('=')?;
    if after.is_empty() || parse_pomodoro_start_suffix(after).is_err() {
        return None;
    }
    let displayed = parent_trimmed
        .split_whitespace()
        .next()
        .unwrap_or(parent_trimmed);
    let drop_suffix = drop_text
        .filter(|text| !text.is_empty())
        .map(|text| format!("~{text}"))
        .unwrap_or_default();
    let beside = format!("{}{drop_suffix}", glued_named_start("", name, after));
    let before = format!("{}{drop_suffix}", glued_named_start(after, name, ""));
    Some(format!(
        "`{displayed}` gives the timing after a second `=`; write `{beside}` or `{before}`"
    ))
}

/// A quoted `#` name may be followed by a trailing X only in retired
/// spelling; its duration belongs before the `#`.
pub(super) fn retired_literal_trailing_timing_error(
    token: &str,
    suffix: &str,
    drop_text: Option<&str>,
    timing: Option<&(usize, String)>,
) -> Option<String> {
    let (offset, timing_text) = timing?;
    if token.as_bytes().get(*offset) == Some(&b'@') || timing_text.is_empty() {
        return None;
    }
    let name_start = named_start_name_offset(suffix.len(), NameSpelling::Hash);
    let raw_name = token.get(name_start.saturating_sub(1)..*offset)?;
    let drop_suffix = drop_text
        .filter(|text| !text.is_empty())
        .map(|text| format!("~{text}"))
        .unwrap_or_default();
    let suggestion = format!("={timing_text}{raw_name}{drop_suffix}");
    Some(retired_start_spelling_error(
        token,
        "a `#` name takes its timing before the name",
        &suggestion,
    ))
}

/// E4 for a well-formed named token with extra text or child lines.
/// `token` is the token without its drop part; a multi-word hint keeps the
/// typed `~<K>` and the typed `#` or bare spelling.
pub(super) fn named_shape_error_with_drop(
    token: &str,
    suffix: &str,
    name: &str,
    parent_trimmed: &str,
    len: usize,
    drop_text: Option<&str>,
    spelling: NameSpelling,
    is_literal: bool,
) -> String {
    if name.is_empty()
        && let Some(nospace) = named_nospace_error(suffix, parent_trimmed, len)
    {
        return nospace;
    }
    let mut message = pomodoro_named_start_shape_error(token, suffix, name);
    // A literal's spaces are inside the token: trailing words are extra
    // text, never a join-with-`-` hint.
    if !is_literal && !name.is_empty() && parent_trimmed.len() > len {
        let extra = parent_trimmed[len..].trim_start();
        let words: Vec<&str> = extra.split_whitespace().collect();
        if !words.is_empty()
            && words
                .iter()
                .all(|word| is_pomodoro_selector_component(word))
        {
            let joined = words.join("-");
            let drop_suffix =
                drop_text.map(|text| format!("~{text}")).unwrap_or_default();
            let suggestion = format!(
                "{}{drop_suffix}",
                echo_named_start(spelling, suffix, &format!("{name}-{joined}"))
            );
            message.push_str(&format!(
                "; to name a multi-word Pomodoro, join the words with `-`: `{suggestion}`"
            ));
        }
    }
    message
}

/// Teaching error when a dash continues a bare name (`=deep-work`).
pub(super) fn glued_timing_diagnostic(
    parent_trimmed: &str,
    len: usize,
    suffix: &str,
) -> Option<(String, (usize, usize))> {
    let rest = parent_trimmed.get(len..)?;
    if rest.is_empty()
        || !rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
    {
        return None;
    }
    let token = parent_trimmed
        .split_whitespace()
        .next()
        .unwrap_or(parent_trimmed);
    if let Some(EqualsToken::Start {
        name: Some(name),
        name_spelling: Some(NameSpelling::Bare),
        timing: Some((_, timing)),
        ..
    }) = session_equals_token(parent_trimmed)
        && let Some(dash) = timing.find('-')
    {
        let before_dash = &timing[..dash];
        let full_name = format!("{name}{before_dash}-{}", rest);
        if is_pomodoro_selector_component(&full_name) {
            let hash_form = format!("={suffix}#{full_name}");
            return Some((
                pomodoro_glued_timing_error(token, &hash_form),
                (len.saturating_sub(1), len + rest.len()),
            ));
        }
    }
    let name_len = rest
        .bytes()
        .take_while(|byte| is_pomodoro_selector_byte(*byte) && *byte != b'-')
        .count();
    let candidate = rest.get(..name_len)?;
    if candidate.is_empty()
        || close_after_eq_parts(candidate).is_none()
        || !is_pomodoro_selector_component(candidate)
    {
        return None;
    }
    let suggestion = format!("={suffix}#{candidate}");
    Some((
        pomodoro_named_start_close_error(token, &suggestion),
        (len, len + name_len),
    ))
}

/// Absolute byte offset of a whole-item start token's `after_tilde` text
/// (the drop list after the first `~`), so drop diagnostics point at the
/// original input. `drop_offset` is the token-relative offset of the `~`.
fn start_drop_offset(parent_line: &ItemLine<'_>, drop_offset: usize) -> usize {
    let leading =
        parent_line.raw.text.len() - parent_line.raw.text.trim_start().len();
    parent_line.raw.start + leading + drop_offset + 1
}

/// Lex a start drop part for execution: a valid list, an incomplete
/// separator error, or the list's own diagnostic. `token_text` is the
/// display token interpolated into diagnostics.
fn lex_start_drop_for_execution(
    parent_line: &ItemLine<'_>,
    token_text: &str,
    drop_offset: usize,
    after_tilde: &str,
) -> Result<Vec<u32>, String> {
    let offset = start_drop_offset(parent_line, drop_offset);
    match lex_start_drop(after_tilde, offset, token_text) {
        Ok(StartDropOutcome::Valid(lex)) => Ok(lex.drop),
        Ok(StartDropOutcome::Incomplete(incomplete)) => Err(
            close_selection_incomplete_error(token_text, incomplete.separator),
        ),
        Err(error) => Err(error.message),
    }
}

/// Whether the spaceless join of a start line lexes as a valid whole-item
/// start with a drop or timing list, in which case the no-spaces hint wins
/// over the shape error.
pub(super) fn spaceless_start_drop_is_valid(nospace: &str) -> bool {
    let Some(EqualsToken::Start {
        suffix,
        name,
        drop,
        timing,
        len,
        ..
    }) = session_equals_token(nospace)
    else {
        return false;
    };
    if len != nospace.len() {
        return false;
    }
    if drop.is_none() && timing.is_none() {
        return false;
    }
    let effective = effective_start_timing(&suffix, &timing);
    if parse_pomodoro_start_suffix(&effective).is_err() {
        return false;
    }
    if let Some(selector) = name
        && (selector.is_empty() || !is_pomodoro_selector_component(&selector))
    {
        return false;
    }
    if let Some((_, after_tilde)) = drop
        && !lex_start_drop(&after_tilde, 0, nospace)
            .is_ok_and(|outcome| matches!(outcome, StartDropOutcome::Valid(_)))
    {
        return false;
    }
    // A timing part, when present, must itself be a valid `<X>`.
    if let Some((_, after_at)) = timing
        && parse_pomodoro_start_suffix(&after_at).is_err()
    {
        return false;
    }
    true
}

/// Whether the spaceless join's first extra word starts a timing, in which
/// case the timing no-space hint wins over the drop hint.
pub(super) fn spaceless_extra_is_timing(
    parent_trimmed: &str,
    len: usize,
) -> bool {
    let extra = parent_trimmed.get(len..).unwrap_or("").trim_start();
    extra.split_whitespace().next().is_some_and(|word| {
        word.as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
    })
}

/// E4 no-space variant for `=# <word>`: the name must follow `#` directly.
pub(super) fn named_nospace_error(
    suffix: &str,
    parent_trimmed: &str,
    len: usize,
) -> Option<String> {
    let extra = parent_trimmed.get(len..)?.trim_start();
    let word = extra.split_whitespace().next()?;
    if word.is_empty() {
        return None;
    }
    let sigil = "=";
    Some(pomodoro_named_start_nospace_error(sigil, suffix, word))
}

/// Absolute byte offset of a whole-item close token's `after_x` text (the
/// lists after `x`), so selection diagnostics point at the original input.
/// `first` is the parent line's first whitespace-delimited token.
fn close_after_x_offset(
    parent_line: &ItemLine<'_>,
    first: &str,
    after_x: &str,
) -> usize {
    let leading =
        parent_line.raw.text.len() - parent_line.raw.text.trim_start().len();
    parent_line.raw.start + leading + (first.len() - after_x.len())
}

/// Whole-item session grammar: `x[<N>][!<M>]` closes, `=`/`=<X>` starts.
///
/// A same-line chain has already been split upstream in `draft.rs`: chain
/// siblings are exact single-token items, while an inline-close owner
/// carries exactly `x… <entry>` on its parent line. Starts still only ever
/// see exact single-token items here.
///
/// Runs after the `:` task-link query check (before session operators,
/// caret links, and ordinary parsing). Returns `Ok(None)` when the item is
/// not a session token and ordinary parsing should continue. Returns
/// `Ok(Some(outcome))` for an exact single-token close or start. Returns
/// `Err` for every near miss: a leading `x` token with markers or child
/// lines; a retired `=x`/`=X`/`=*`/`=!` close (it names the bare rewrite);
/// a counted start token (`=3`, `=-2`, `=3-`, `=2-1`, `=0`) with anything
/// else; or an exact start token with child lines. Near misses never fall
/// through as ordinary tasks. A bare token followed by more text on the same
/// line (`= foo`, `=- foo`, `== foo`, `=-)`), every other `x` shape (`xx`,
/// `xa`, `x.`, `x-ray`) and capitalized `X…`, doubled lookalikes that are no
/// claimed start or close tail (`==xyz`, `==foo`, `===`), and mid-body tokens (`Plan =3`,
/// `Plan ==3`, `a=3`, `Plan x1`) stay ordinary prose: a bare sign run
/// followed by prose stays prose while a counted token claims its item.
///
/// A selection-shaped first token (`x` followed by a digit, `,`, `*`, `!`,
/// `~`, or `@`) claims the item the same way: an exact single-token item
/// lexes its lists (a dangling separator is an incomplete error here),
/// while trailing text on the parent line lexes as the inline Work Log
/// entry through the shared inline lexer.
pub(super) fn parse_pomodoro_equals_item<'a>(
    item: &CaptureItem<'a>,
    parent_line: &ItemLine<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
) -> Result<Option<ParsedCaptureItemOutcome<'a>>, String> {
    let parent_trimmed = parent_line.raw.text.trim();
    let Some(token) = session_equals_token(parent_trimmed) else {
        return Ok(None);
    };
    let parent_clip = super::clip_placement::clip_request_in_range(
        directive_occurrences,
        parent_line.raw.start,
        parent_line.raw.end,
    );
    match token {
        EqualsToken::Split {
            base,
            selectors,
            len,
        } => {
            let Some(first) = parent_trimmed.split_whitespace().next() else {
                return Ok(None);
            };
            // A mid-body `=/` never reaches here, but guard anyway: the
            // token must start the trimmed line.
            if !parent_trimmed.starts_with("=/") {
                return Ok(None);
            }
            // Validate selectors before shape: empty text is an incomplete
            // or malformed selector, never a task.
            for selector in &selectors {
                if selector.text.is_empty() {
                    return Err(pomodoro_split_selector_error(first, ""));
                }
                if !selector.literal
                    && !is_pomodoro_selector_component(&selector.text)
                {
                    return Err(pomodoro_split_selector_error(
                        first,
                        &selector.text,
                    ));
                }
            }
            if let Some(base_name) = base.as_deref()
                && !is_pomodoro_selector_component(base_name)
            {
                return Err(pomodoro_split_selector_error(first, base_name));
            }
            let single_token_parent =
                parent_trimmed == first && first.len() == len;
            if !single_token_parent || item.lines.len() != 1 {
                return Err(pomodoro_split_shape_error(first));
            }
            if forced_route.is_some() || forced_section.is_some() {
                return Err(POMODORO_SPLIT_FORCED_ERROR.to_string());
            }
            let spec = PomodoroSplitSpec {
                raw: first.to_string(),
                base,
                selectors,
            };
            Ok(Some(parsed_capture_item_outcome(
                item,
                ParsedCaptureText {
                    body: first.to_string(),
                    clip: None,
                    route: None,
                    kind: CaptureKind::PomodoroSplit { spec },
                    scheduled_offset: None,
                    priority_level: None,
                    fresh: None,
                    task_tags: Vec::new(),
                    snooze: None,
                    sub_bullets: Vec::new(),
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    type_marker: None,
                    merge_in: None,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                },
                Vec::new(),
                None,
            )))
        }
        EqualsToken::Merge { src, dests, len } => {
            let Some(first_token) = parent_trimmed.split_whitespace().next()
            else {
                return Ok(None);
            };
            if !parent_trimmed.starts_with("=*") {
                return Ok(None);
            }
            let first = parent_trimmed.get(..len).unwrap_or(first_token);
            for dest in &dests {
                if dest.text.is_empty() {
                    return Err(pomodoro_merge_selector_error(first, ""));
                }
                if !dest.literal && !is_pomodoro_selector_component(&dest.text)
                {
                    return Err(pomodoro_merge_selector_error(
                        first, &dest.text,
                    ));
                }
            }
            if let Some(src_name) = src.as_deref()
                && (src_name.is_empty()
                    || (!src_name.contains(char::is_whitespace)
                        && !is_pomodoro_selector_component(src_name)))
            {
                return Err(pomodoro_merge_selector_error(first, src_name));
            }
            let single_token_parent =
                parent_trimmed == first && first.len() == len;
            if !single_token_parent || item.lines.len() != 1 {
                return Err(pomodoro_merge_shape_error(first));
            }
            if forced_route.is_some() || forced_section.is_some() {
                return Err(POMODORO_MERGE_FORCED_ERROR.to_string());
            }
            let spec = PomodoroMergeSpec {
                raw: first.to_string(),
                src,
                dests,
            };
            Ok(Some(parsed_capture_item_outcome(
                item,
                ParsedCaptureText {
                    body: first.to_string(),
                    clip: None,
                    route: None,
                    kind: CaptureKind::PomodoroMerge { spec },
                    scheduled_offset: None,
                    priority_level: None,
                    fresh: None,
                    task_tags: Vec::new(),
                    snooze: None,
                    sub_bullets: Vec::new(),
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    type_marker: None,
                    merge_in: None,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                },
                Vec::new(),
                None,
            )))
        }
        EqualsToken::Past { len } => {
            use crate::native::capture_language::past::{
                split_past_token, validate_past_e, PastEOutcome,
            };
            const PAST_FORCED_ERROR: &str = "Pomodoro past `x=` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the past alone";
            let raw_token = parent_trimmed.get(..len).unwrap_or(parent_trimmed);
            let Some(split) = split_past_token(raw_token) else {
                return Ok(None);
            };
            let valid = match validate_past_e(raw_token, &split) {
                PastEOutcome::Invalid(message) => {
                    return Err(message);
                }
                PastEOutcome::Incomplete { message, .. } => {
                    return Err(message);
                }
                PastEOutcome::Valid(valid) => valid,
            };
            if forced_route.is_some() || forced_section.is_some() {
                return Err(PAST_FORCED_ERROR.to_string());
            }
            let leading = parent_line.raw.text.len()
                - parent_line.raw.text.trim_start().len();
            let token_abs_start = parent_line.raw.start + leading;
            let close_base = token_abs_start + split.close_offset;
            let lexed_selection = match lex_close_selection(
                &split.close_text,
                close_base,
                raw_token,
            ) {
                Ok(CloseSelectionOutcome::Valid(lex)) => lex,
                Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                    return Err(close_selection_incomplete_error(
                        raw_token,
                        incomplete.separator,
                    ));
                }
                Err(error) => return Err(error.message),
            };
            let single_token_parent = parent_trimmed == raw_token;
            if single_token_parent && item.lines.len() == 1 {
                let mut close = close_spec_from_lex(
                    split.close_text.clone(),
                    &lexed_selection,
                );
                close.log = Vec::new();
                let spec = PomodoroPastSpec {
                    raw: raw_token.to_string(),
                    name: valid.name.clone(),
                    name_is_literal: valid.name_is_literal,
                    blocks: valid.blocks,
                    blocks_typed: valid.blocks_typed,
                    repair: split.repair,
                    segment: valid.segment.clone(),
                    links: Vec::new(),
                    close,
                    stack: PastStackPos {
                        index: 1,
                        size: 1,
                        offset_blocks: 0,
                        pin: None,
                        lead_blocks: None,
                    },
                };
                let body = parent_trimmed.to_string();
                return Ok(Some(parsed_capture_item_outcome(
                    item,
                    ParsedCaptureText {
                        body,
                        clip: None,
                        route: None,
                        kind: CaptureKind::PomodoroPast { spec },
                        scheduled_offset: None,
                        priority_level: None,
                        fresh: None,
                        task_tags: Vec::new(),
                        snooze: None,
                        sub_bullets: Vec::new(),
                        dependencies: Vec::new(),
                        blocked_tasks: Vec::new(),
                        relations: Vec::new(),
                        dependency_target: None,
                        type_marker: None,
                        merge_in: None,
                        sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    },
                    Vec::new(),
                    None,
                )));
            }
            if single_token_parent {
                let lexed = match lex_close_selection(
                    &split.close_text,
                    close_base,
                    raw_token,
                ) {
                    Ok(CloseSelectionOutcome::Valid(lex)) => lex,
                    Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                        return Err(close_selection_incomplete_error(
                            raw_token,
                            incomplete.separator,
                        ));
                    }
                    Err(error) => return Err(error.message),
                };
                match lex_close_log_bullets_with_clips(
                    &item.lines[1..],
                    raw_token,
                    lexed.in_progress.as_deref(),
                    &lexed.park,
                    &lexed.complete,
                    &lexed.drop,
                    lexed.park_all,
                    lexed.complete_all,
                    directive_occurrences,
                ) {
                    Err(error) => return Err(error.message),
                    Ok(lexed_bullets) => {
                        if let Some(dangling) = lexed_bullets.dangling.first() {
                            return Err(match dangling.index {
                                Some(index) => close_log_dangling_error(
                                    &format!("- {index}"),
                                    index,
                                ),
                                None => close_log_star_dangling_error(),
                            });
                        }
                        let mut close = close_spec_from_lex(
                            split.close_text.clone(),
                            &lexed,
                        );
                        close.log =
                            log_entries_from_lex(&lexed_bullets.entries);
                        let spec = PomodoroPastSpec {
                            raw: raw_token.to_string(),
                            name: valid.name.clone(),
                            name_is_literal: valid.name_is_literal,
                            blocks: valid.blocks,
                            blocks_typed: valid.blocks_typed,
                            repair: split.repair,
                            segment: valid.segment.clone(),
                            links: Vec::new(),
                            close,
                            stack: PastStackPos {
                                index: 1,
                                size: 1,
                                offset_blocks: 0,
                                pin: None,
                                lead_blocks: None,
                            },
                        };
                        let body = parent_trimmed.to_string();
                        return Ok(Some(parsed_capture_item_outcome(
                            item,
                            ParsedCaptureText {
                                body,
                                clip: None,
                                route: None,
                                kind: CaptureKind::PomodoroPast { spec },
                                scheduled_offset: None,
                                priority_level: None,
                                fresh: None,
                                task_tags: Vec::new(),
                                snooze: None,
                                sub_bullets: Vec::new(),
                                dependencies: Vec::new(),
                                blocked_tasks: Vec::new(),
                                relations: Vec::new(),
                                dependency_target: None,
                                type_marker: None,
                                merge_in: None,
                                sase_block:
                                    super::sase_block::SaseBlockIntent::NoEdit,
                            },
                            Vec::new(),
                            None,
                        )));
                    }
                }
            }
            let default_index = default_log_index_with_all(
                lexed_selection.in_progress.as_deref(),
                &lexed_selection.park,
                &lexed_selection.complete,
                &lexed_selection.drop,
                lexed_selection.park_all,
                lexed_selection.complete_all,
            );
            let has_bullet_child = item.lines[1..].iter().any(|line| {
                !matches!(
                    classify_authored_line_capped(line.raw, TWO_LEVEL_CAP),
                    AuthoredLineClass::EmptyOrPlaceholder
                )
            });
            let tail_text = parent_trimmed.get(raw_token.len()..).unwrap_or("");
            let tail_start = token_abs_start + raw_token.len();
            let tail_raw = RawLine {
                text: tail_text,
                start: tail_start,
                end: tail_start + tail_text.len(),
            };
            let tail_tokens = tokenize_line_with_spans(&tail_raw);
            match lex_past_task_link_tail(&tail_tokens) {
                Err(message) => return Err(message),
                Ok(Some(tail)) => {
                    // An unresolved `:query` never executes: it refuses the
                    // whole batch before anything is staged.
                    if let Some(query) = tail.queries.first() {
                        return Err(query.error());
                    }
                    let links = tail.links;
                    let mut close = close_spec_from_lex(
                        split.close_text.clone(),
                        &lexed_selection,
                    );
                    if has_bullet_child {
                        let bullets = lex_close_log_bullets_with_clips(
                            &item.lines[1..],
                            raw_token,
                            lexed_selection.in_progress.as_deref(),
                            &lexed_selection.park,
                            &lexed_selection.complete,
                            &lexed_selection.drop,
                            lexed_selection.park_all,
                            lexed_selection.complete_all,
                            directive_occurrences,
                        )
                        .map_err(|error| error.message)?;
                        if let Some(dangling) = bullets.dangling.first() {
                            return Err(match dangling.index {
                                Some(index) => close_log_dangling_error(
                                    &format!("- {index}"),
                                    index,
                                ),
                                None => close_log_star_dangling_error(),
                            });
                        }
                        close.log = log_entries_from_lex(&bullets.entries);
                    }
                    let spec = PomodoroPastSpec {
                        raw: raw_token.to_string(),
                        name: valid.name.clone(),
                        name_is_literal: valid.name_is_literal,
                        blocks: valid.blocks,
                        blocks_typed: valid.blocks_typed,
                        repair: split.repair,
                        segment: valid.segment.clone(),
                        links,
                        close,
                        stack: PastStackPos {
                            index: 1,
                            size: 1,
                            offset_blocks: 0,
                            pin: None,
                            lead_blocks: None,
                        },
                    };
                    return Ok(Some(parsed_capture_item_outcome(
                        item,
                        ParsedCaptureText {
                            body: raw_token.to_string(),
                            clip: None,
                            route: None,
                            kind: CaptureKind::PomodoroPast { spec },
                            scheduled_offset: None,
                            priority_level: None,
                            fresh: None,
                            task_tags: Vec::new(),
                            snooze: None,
                            sub_bullets: Vec::new(),
                            dependencies: Vec::new(),
                            blocked_tasks: Vec::new(),
                            relations: Vec::new(),
                            dependency_target: None,
                            type_marker: None,
                            merge_in: None,
                            sase_block:
                                super::sase_block::SaseBlockIntent::NoEdit,
                        },
                        Vec::new(),
                        None,
                    )));
                }
                Ok(None) => {}
            }
            match lex_close_inline_entry_with_all(
                &tail_tokens,
                raw_token,
                lexed_selection.in_progress.as_deref(),
                &lexed_selection.park,
                &lexed_selection.complete,
                &lexed_selection.drop,
                lexed_selection.park_all,
                lexed_selection.complete_all,
            ) {
                Err(error) => Err(error.message),
                Ok(CloseInlineLex::Dangling { index, .. }) => {
                    if has_bullet_child {
                        let bullet = match index {
                            Some(number) => format!("- {number}"),
                            None => "- *".to_string(),
                        };
                        return Err(close_inline_mixing_error(&bullet));
                    }
                    if let Some(clip) = parent_clip.clone() {
                        let mut close = close_spec_from_lex(
                            split.close_text.clone(),
                            &lexed_selection,
                        );
                        close.log = vec![inline_dangling_clip_slot(
                            index,
                            clip,
                            ClipSourceIdentity {
                                line: parent_line.line_number,
                                start: parent_line.raw.start,
                                end: parent_line.raw.end,
                                ordinal: 0,
                            },
                            raw_token,
                            default_index,
                        )];
                        let spec = PomodoroPastSpec {
                            raw: raw_token.to_string(),
                            name: valid.name.clone(),
                            name_is_literal: valid.name_is_literal,
                            blocks: valid.blocks,
                            blocks_typed: valid.blocks_typed,
                            repair: split.repair,
                            segment: valid.segment.clone(),
                            links: Vec::new(),
                            close,
                            stack: PastStackPos {
                                index: 1,
                                size: 1,
                                offset_blocks: 0,
                                pin: None,
                                lead_blocks: None,
                            },
                        };
                        return Ok(Some(parsed_capture_item_outcome(
                            item,
                            ParsedCaptureText {
                                body: parent_trimmed.to_string(),
                                clip: None,
                                route: None,
                                kind: CaptureKind::PomodoroPast { spec },
                                scheduled_offset: None,
                                priority_level: None,
                                fresh: None,
                                task_tags: Vec::new(),
                                snooze: None,
                                sub_bullets: Vec::new(),
                                dependencies: Vec::new(),
                                blocked_tasks: Vec::new(),
                                relations: Vec::new(),
                                dependency_target: None,
                                type_marker: None,
                                merge_in: None,
                                sase_block:
                                    super::sase_block::SaseBlockIntent::NoEdit,
                            },
                            Vec::new(),
                            None,
                        )));
                    }
                    match index {
                        None => {
                            let head = format!("{raw_token} *");
                            Err(close_inline_star_dangling_error(&head))
                        }
                        Some(number) => {
                            let head = format!("{raw_token} {number}");
                            Err(close_inline_dangling_error(
                                &head, number, false,
                            ))
                        }
                    }
                }
                Ok(entry @ CloseInlineLex::Entry { .. }) => {
                    let (index, index_range, text, all) = match &entry {
                        CloseInlineLex::Entry {
                            index,
                            index_range,
                            text,
                            all,
                            ..
                        } => (*index, *index_range, text.clone(), *all),
                        CloseInlineLex::Dangling { .. } => unreachable!(),
                    };
                    if has_bullet_child {
                        let bullet = if all {
                            format!("- * {text}")
                        } else if index_range.is_none()
                            && close_first_bullet_is_unnumbered(
                                &item.lines[1..],
                            )
                        {
                            format!("- {text}")
                        } else {
                            format!("- {} {text}", index.unwrap_or(1))
                        };
                        return Err(close_inline_mixing_error(&bullet));
                    }
                    let mut close = close_spec_from_lex(
                        split.close_text.clone(),
                        &lexed_selection,
                    );
                    close.log = vec![log_entry_from_inline(
                        &entry,
                        raw_token,
                        default_index,
                    )];
                    let spec = PomodoroPastSpec {
                        raw: raw_token.to_string(),
                        name: valid.name.clone(),
                        name_is_literal: valid.name_is_literal,
                        blocks: valid.blocks,
                        blocks_typed: valid.blocks_typed,
                        repair: split.repair,
                        segment: valid.segment.clone(),
                        links: Vec::new(),
                        close,
                        stack: PastStackPos {
                            index: 1,
                            size: 1,
                            offset_blocks: 0,
                            pin: None,
                            lead_blocks: None,
                        },
                    };
                    let body = raw_token.to_string();
                    Ok(Some(parsed_capture_item_outcome(
                        item,
                        ParsedCaptureText {
                            body,
                            clip: None,
                            route: None,
                            kind: CaptureKind::PomodoroPast { spec },
                            scheduled_offset: None,
                            priority_level: None,
                            fresh: None,
                            task_tags: Vec::new(),
                            snooze: None,
                            sub_bullets: Vec::new(),
                            dependencies: Vec::new(),
                            blocked_tasks: Vec::new(),
                            relations: Vec::new(),
                            dependency_target: None,
                            type_marker: None,
                            merge_in: None,
                            sase_block:
                                super::sase_block::SaseBlockIntent::NoEdit,
                        },
                        Vec::new(),
                        None,
                    )))
                }
            }
        }
        EqualsToken::Close => {
            let Some(first) = parent_trimmed.split_whitespace().next() else {
                return Ok(None);
            };
            // A `==x`-family close shape is retired. The lexer only yields
            // `Close` here for a claimed close tail, so it gets the close
            // migration message below.
            if first.starts_with("==") {
                let close_spelling =
                    retired_whole_item_close_rewrite(&first[1..])
                        .unwrap_or_default();
                return Err(pomodoro_double_close_error(
                    first,
                    &close_spelling,
                ));
            }
            // A retired `=x`/`=*`/`=!` close fails with the bare rewrite of
            // the whole line, so an inline entry survives the correction.
            if let Some(rewritten) = retired_whole_item_close_rewrite(first) {
                let rewrite =
                    format!("{rewritten}{}", &parent_trimmed[first.len()..]);
                return Err(retired_whole_item_close_error(first, &rewrite));
            }
            let leading = parent_line.raw.text.len()
                - parent_line.raw.text.trim_start().len();
            let token_start = parent_line.raw.start + leading;
            let prefix = match lex_close_prefix(
                first,
                ClosePrefixCase::WholeItem,
                token_start,
            ) {
                ClosePrefixOutcome::Error(error) => {
                    return Err(close_prefix_error_message(
                        first,
                        parent_trimmed,
                        &error,
                    ));
                }
                ClosePrefixOutcome::Prose => {
                    if let Some(error) =
                        lex_equals_sized_close(first, token_start)
                    {
                        return Err(error.message);
                    }
                    return Ok(None);
                }
                ClosePrefixOutcome::Valid(prefix) => prefix,
            };
            let size = prefix.size.clone();
            let selection_after_x = if prefix.after_x.is_empty() {
                None
            } else {
                Some(prefix.after_x)
            };
            let single_token_parent = parent_trimmed == first;
            if single_token_parent && item.lines.len() == 1 {
                if forced_route.is_some() || forced_section.is_some() {
                    return Err(POMODORO_CLOSE_FORCED_ERROR.to_string());
                }
                let raw = parent_trimmed.to_string();
                let spec = match selection_after_x {
                    None => PomodoroCloseSpec::plain(raw.clone())
                        .with_size(size.clone()),
                    Some(after_x) => {
                        let offset =
                            close_after_x_offset(parent_line, first, after_x);
                        match lex_close_selection(after_x, offset, first) {
                            Ok(CloseSelectionOutcome::Valid(lex)) => {
                                close_spec_from_lex(raw.clone(), &lex)
                                    .with_size(size.clone())
                            }
                            Ok(CloseSelectionOutcome::Incomplete(
                                incomplete,
                            )) => {
                                return Err(close_selection_incomplete_error(
                                    first,
                                    incomplete.separator,
                                ));
                            }
                            Err(error) => return Err(error.message),
                        }
                    }
                };
                return Ok(Some(parsed_capture_item_outcome(
                    item,
                    ParsedCaptureText {
                        body: raw,
                        clip: None,
                        route: None,
                        kind: CaptureKind::PomodoroClose { spec },
                        scheduled_offset: None,
                        priority_level: None,
                        fresh: None,
                        task_tags: Vec::new(),
                        snooze: None,
                        sub_bullets: Vec::new(),
                        dependencies: Vec::new(),
                        blocked_tasks: Vec::new(),
                        relations: Vec::new(),
                        dependency_target: None,
                        type_marker: None,
                        merge_in: None,
                        sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    },
                    Vec::new(),
                    None,
                )));
            }
            if single_token_parent {
                // A single-token parent with Work Log bullet child lines:
                // lex the selection once (a broken list reports its own
                // diagnostic, a dangling separator stays incomplete), then
                // the shared bullet lexer. Bullet text never reaches
                // `resolve_line`, so markers stay literal.
                if forced_route.is_some() || forced_section.is_some() {
                    return Err(POMODORO_CLOSE_FORCED_ERROR.to_string());
                }
                let lexed_selection = match selection_after_x {
                    None => CloseSelectionLex {
                        in_progress: None,
                        park: Vec::new(),
                        complete: Vec::new(),
                        drop: Vec::new(),
                        park_all: false,
                        complete_all: false,
                        in_progress_range: None,
                        park_range: None,
                        complete_range: None,
                        drop_range: None,
                    },
                    Some(after_x) => {
                        let offset =
                            close_after_x_offset(parent_line, first, after_x);
                        match lex_close_selection(after_x, offset, first) {
                            Ok(CloseSelectionOutcome::Valid(lex)) => lex,
                            Ok(CloseSelectionOutcome::Incomplete(
                                incomplete,
                            )) => {
                                return Err(close_selection_incomplete_error(
                                    first,
                                    incomplete.separator,
                                ));
                            }
                            Err(error) => return Err(error.message),
                        }
                    }
                };
                match lex_close_log_bullets_with_clips(
                    &item.lines[1..],
                    first,
                    lexed_selection.in_progress.as_deref(),
                    &lexed_selection.park,
                    &lexed_selection.complete,
                    &lexed_selection.drop,
                    lexed_selection.park_all,
                    lexed_selection.complete_all,
                    directive_occurrences,
                ) {
                    Err(error) => return Err(error.message),
                    Ok(lexed) => {
                        if let Some(dangling) = lexed.dangling.first() {
                            return Err(match dangling.index {
                                Some(index) => close_log_dangling_error(
                                    &format!("- {index}"),
                                    index,
                                ),
                                None => close_log_star_dangling_error(),
                            });
                        }
                        let mut spec = close_spec_from_lex(
                            first.to_string(),
                            &lexed_selection,
                        )
                        .with_size(size.clone());
                        spec.log = log_entries_from_lex(&lexed.entries);
                        let body = parent_trimmed.to_string();
                        return Ok(Some(parsed_capture_item_outcome(
                            item,
                            ParsedCaptureText {
                                body,
                                clip: None,
                                route: None,
                                kind: CaptureKind::PomodoroClose { spec },
                                scheduled_offset: None,
                                priority_level: None,
                                fresh: None,
                                task_tags: Vec::new(),
                                snooze: None,
                                sub_bullets: Vec::new(),
                                dependencies: Vec::new(),
                                blocked_tasks: Vec::new(),
                                relations: Vec::new(),
                                dependency_target: None,
                                type_marker: None,
                                merge_in: None,
                                sase_block:
                                    super::sase_block::SaseBlockIntent::NoEdit,
                            },
                            Vec::new(),
                            None,
                        )));
                    }
                }
            }
            // A parent line with an inline Work Log entry: the text after
            // the close token lexes through the shared inline lexer, so
            // `x<sel> [<n>] <text>` executes byte for byte like its bullet
            // form. The draft split already separated any trailing session
            // chain, so the tail here is exactly the entry.
            if forced_route.is_some() || forced_section.is_some() {
                return Err(POMODORO_CLOSE_FORCED_ERROR.to_string());
            }
            let lexed_selection = match selection_after_x {
                None => CloseSelectionLex {
                    in_progress: None,
                    park: Vec::new(),
                    complete: Vec::new(),
                    drop: Vec::new(),
                    park_all: false,
                    complete_all: false,
                    in_progress_range: None,
                    park_range: None,
                    complete_range: None,
                    drop_range: None,
                },
                Some(after_x) => {
                    let offset =
                        close_after_x_offset(parent_line, first, after_x);
                    match lex_close_selection(after_x, offset, first) {
                        Ok(CloseSelectionOutcome::Valid(lex)) => lex,
                        Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                            return Err(close_selection_incomplete_error(
                                first,
                                incomplete.separator,
                            ));
                        }
                        Err(error) => return Err(error.message),
                    }
                }
            };
            let line_tokens = tokenize_line_with_spans(&parent_line.raw);
            let tail_tokens: Vec<Token<'_>> =
                if line_tokens.first().is_some_and(|token| token.text == first)
                {
                    line_tokens[1..].to_vec()
                } else {
                    // Fallback for leading-whitespace quirks: skip the close
                    // token by text match.
                    let mut skipped = false;
                    let mut tail = Vec::new();
                    for token in line_tokens {
                        if !skipped && token.text == first {
                            skipped = true;
                            continue;
                        }
                        if skipped {
                            tail.push(token);
                        }
                    }
                    tail
                };
            let default_index = default_log_index_with_all(
                lexed_selection.in_progress.as_deref(),
                &lexed_selection.park,
                &lexed_selection.complete,
                &lexed_selection.drop,
                lexed_selection.park_all,
                lexed_selection.complete_all,
            );
            let has_bullet_child = item.lines[1..].iter().any(|line| {
                !matches!(
                    classify_authored_line_capped(line.raw, TWO_LEVEL_CAP),
                    AuthoredLineClass::EmptyOrPlaceholder
                )
            });
            match lex_close_inline_entry_with_all(
                &tail_tokens,
                first,
                lexed_selection.in_progress.as_deref(),
                &lexed_selection.park,
                &lexed_selection.complete,
                &lexed_selection.drop,
                lexed_selection.park_all,
                lexed_selection.complete_all,
            ) {
                Err(error) => Err(error.message),
                Ok(CloseInlineLex::Dangling { index, .. }) => {
                    if has_bullet_child {
                        let bullet = match index {
                            Some(number) => format!("- {number}"),
                            None => "- *".to_string(),
                        };
                        return Err(close_inline_mixing_error(&bullet));
                    }
                    if let Some(clip) = parent_clip.clone() {
                        let mut spec = close_spec_from_lex(
                            first.to_string(),
                            &lexed_selection,
                        )
                        .with_size(size.clone());
                        spec.log = vec![inline_dangling_clip_slot(
                            index,
                            clip,
                            ClipSourceIdentity {
                                line: parent_line.line_number,
                                start: parent_line.raw.start,
                                end: parent_line.raw.end,
                                ordinal: 0,
                            },
                            first,
                            default_index,
                        )];
                        return Ok(Some(parsed_capture_item_outcome(
                            item,
                            ParsedCaptureText {
                                body: first.to_string(),
                                clip: None,
                                route: None,
                                kind: CaptureKind::PomodoroClose { spec },
                                scheduled_offset: None,
                                priority_level: None,
                                fresh: None,
                                task_tags: Vec::new(),
                                snooze: None,
                                sub_bullets: Vec::new(),
                                dependencies: Vec::new(),
                                blocked_tasks: Vec::new(),
                                relations: Vec::new(),
                                dependency_target: None,
                                type_marker: None,
                                merge_in: None,
                                sase_block:
                                    super::sase_block::SaseBlockIntent::NoEdit,
                            },
                            Vec::new(),
                            None,
                        )));
                    }
                    match index {
                        None => {
                            let head = format!("{first} *");
                            Err(close_inline_star_dangling_error(&head))
                        }
                        Some(number) => {
                            let head = format!("{first} {number}");
                            let plain = is_plain_whole_item_close(first);
                            Err(close_inline_dangling_error(
                                &head, number, plain,
                            ))
                        }
                    }
                }
                Ok(entry @ CloseInlineLex::Entry { .. }) => {
                    let (index, index_range, text, all) = match &entry {
                        CloseInlineLex::Entry {
                            index,
                            index_range,
                            text,
                            all,
                            ..
                        } => (*index, *index_range, text.clone(), *all),
                        CloseInlineLex::Dangling { .. } => unreachable!(),
                    };
                    if has_bullet_child {
                        // A star inline entry suggests the star bullet; a
                        // defaulted inline entry beside unnumbered bullets
                        // suggests the unnumbered form: a numbered suggestion
                        // would itself fail as mixed numbering.
                        let bullet = if all {
                            format!("- * {text}")
                        } else if index_range.is_none()
                            && close_first_bullet_is_unnumbered(
                                &item.lines[1..],
                            )
                        {
                            format!("- {text}")
                        } else {
                            format!("- {} {text}", index.unwrap_or(1))
                        };
                        return Err(close_inline_mixing_error(&bullet));
                    }
                    let mut spec = close_spec_from_lex(
                        first.to_string(),
                        &lexed_selection,
                    )
                    .with_size(size.clone());
                    spec.log = vec![log_entry_from_inline(
                        &entry,
                        first,
                        default_index,
                    )];
                    let body = first.to_string();
                    Ok(Some(parsed_capture_item_outcome(
                        item,
                        ParsedCaptureText {
                            body,
                            clip: None,
                            route: None,
                            kind: CaptureKind::PomodoroClose { spec },
                            scheduled_offset: None,
                            priority_level: None,
                            fresh: None,
                            task_tags: Vec::new(),
                            snooze: None,
                            sub_bullets: Vec::new(),
                            dependencies: Vec::new(),
                            blocked_tasks: Vec::new(),
                            relations: Vec::new(),
                            dependency_target: None,
                            type_marker: None,
                            merge_in: None,
                            sase_block:
                                super::sase_block::SaseBlockIntent::NoEdit,
                        },
                        Vec::new(),
                        None,
                    )))
                }
            }
        }
        EqualsToken::Start {
            suffix,
            counted,
            len,
            name,
            name_spelling,
            name_is_literal,
            drop,
            timing,
            doubled,
        } => {
            let claimed = counted
                || name.is_some()
                || drop.is_some()
                || timing.is_some()
                || parent_trimmed.len() == len;
            if doubled && claimed {
                let token_text =
                    parent_trimmed.get(..len).unwrap_or(parent_trimmed);
                return Err(pomodoro_double_start_error(token_text));
            }
            if let Some(selector) = name {
                let spelling = name_spelling.unwrap_or(NameSpelling::Hash);
                let token_text =
                    parent_trimmed.get(..len).unwrap_or(parent_trimmed);
                let drop_text = drop.as_ref().map(|(_, text)| text.as_str());
                let timing_text =
                    timing.as_ref().map(|(_, text)| text.as_str());
                if let Some(error) = retired_at_start_error(
                    token_text,
                    &suffix,
                    Some(&selector),
                    Some(spelling),
                    name_is_literal,
                    drop_text,
                    timing.as_ref(),
                ) {
                    return Err(error);
                }
                if name_is_literal
                    && let Some(error) = retired_literal_trailing_timing_error(
                        token_text,
                        &suffix,
                        drop_text,
                        timing.as_ref(),
                    )
                {
                    return Err(error);
                }
                // Named diagnostics interpolate the token without the
                // optional parts; `=#~2` reports the empty-name error on
                // `=#`, and `=#@3` the same way.
                let first_opt = drop
                    .as_ref()
                    .map(|(offset, _)| *offset)
                    .into_iter()
                    .chain(timing.as_ref().map(|(offset, _)| *offset))
                    .min();
                let token_without_parts = match first_opt {
                    Some(offset) => {
                        token_text.get(..offset).unwrap_or(token_text)
                    }
                    None => token_text,
                };
                // Suffix and name errors win over the drop/timing lists.
                if let Some(error) = named_token_error(
                    token_without_parts,
                    &suffix,
                    &selector,
                    drop_text,
                    timing_text,
                    spelling,
                    name_is_literal,
                ) {
                    let exact =
                        parent_trimmed.len() == len && item.lines.len() == 1;
                    if exact {
                        return Err(error);
                    }
                    let has_extra = parent_trimmed.len() > len;
                    if selector.is_empty()
                        && has_extra
                        && let Some(nospace) =
                            named_nospace_error(&suffix, parent_trimmed, len)
                    {
                        return Err(nospace);
                    }
                    return Err(error);
                }
                // Both timings win over the dangling-`@` incomplete state.
                if let Some(error) = named_timing_twice_error(
                    token_text,
                    &suffix,
                    &selector,
                    timing_text,
                    drop_text,
                ) {
                    return Err(error);
                }
                // A drop or timing part claims the item, like a counted token.
                let exact =
                    parent_trimmed.len() == len && item.lines.len() == 1;
                if !exact {
                    let has_extra = parent_trimmed.len() > len;
                    let has_children = item.lines.len() > 1;
                    if has_extra || has_children {
                        if let Some(error) = second_equals_timing_error(
                            parent_trimmed,
                            len,
                            &selector,
                            drop_text,
                        ) {
                            return Err(error);
                        }
                        if let Some((message, _)) = glued_timing_diagnostic(
                            parent_trimmed,
                            len,
                            &suffix,
                        ) {
                            return Err(message);
                        }
                        // A broken drop list reports its own error first; a
                        // dangling separator with extra text falls through
                        // to the no-spaces hint or the shape error.
                        if let Some((drop_offset, after_tilde)) = drop.as_ref()
                        {
                            let offset =
                                start_drop_offset(parent_line, *drop_offset);
                            if let Err(error) =
                                lex_start_drop(after_tilde, offset, token_text)
                            {
                                return Err(error.message);
                            }
                        }
                        if has_extra {
                            let nospace: String =
                                parent_trimmed.split_whitespace().collect();
                            if spaceless_start_drop_is_valid(&nospace) {
                                if spaceless_extra_is_timing(
                                    parent_trimmed,
                                    len,
                                ) {
                                    return Err(start_timing_no_spaces_error(
                                        &nospace,
                                    ));
                                }
                                return Err(start_drop_no_spaces_error());
                            }
                        }
                        return Err(named_shape_error_with_drop(
                            token_without_parts,
                            &suffix,
                            &selector,
                            parent_trimmed,
                            len,
                            drop_text,
                            spelling,
                            name_is_literal,
                        ));
                    }
                    return Ok(None);
                }
                let effective = effective_start_timing(&suffix, &timing);
                let mut spec = parse_pomodoro_start_suffix(&effective)?;
                if let Some((drop_offset, after_tilde)) = drop.as_ref() {
                    spec.drop = lex_start_drop_for_execution(
                        parent_line,
                        token_text,
                        *drop_offset,
                        after_tilde,
                    )?;
                }
                if forced_route.is_some() || forced_section.is_some() {
                    return Err(POMODORO_START_FORCED_ERROR.to_string());
                }
                let raw = parent_trimmed.to_string();
                return Ok(Some(parsed_capture_item_outcome(
                    item,
                    ParsedCaptureText {
                        body: raw,
                        clip: None,
                        route: None,
                        kind: CaptureKind::PomodoroStart {
                            spec,
                            pomodoro_name: Some(selector),
                            pomodoro_name_is_literal: name_is_literal,
                        },
                        scheduled_offset: None,
                        priority_level: None,
                        fresh: None,
                        task_tags: Vec::new(),
                        snooze: None,
                        sub_bullets: Vec::new(),
                        dependencies: Vec::new(),
                        blocked_tasks: Vec::new(),
                        relations: Vec::new(),
                        dependency_target: None,
                        type_marker: None,
                        merge_in: None,
                        sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    },
                    Vec::new(),
                    None,
                )));
            }
            // A drop or timing part claims the item, the same way a counted
            // token does. It is never prose, near misses included. A bare `=`
            // followed by separate text (`= ~2`, `= foo`) stays prose.
            let claims = counted || drop.is_some() || timing.is_some();
            let drop_text = drop.as_ref().map(|(_, text)| text.as_str());
            if let Some(error) = retired_at_start_error(
                parent_trimmed,
                &suffix,
                None,
                None,
                false,
                drop_text,
                timing.as_ref(),
            ) {
                return Err(error);
            }
            let exact = parent_trimmed.len() == len && item.lines.len() == 1;
            if !exact {
                if claims
                    || (parent_trimmed.len() == len && item.lines.len() > 1)
                {
                    if let Some((message, _)) =
                        glued_timing_diagnostic(parent_trimmed, len, &suffix)
                    {
                        return Err(message);
                    }
                    let token_text =
                        parent_trimmed.get(..len).unwrap_or(parent_trimmed);
                    // Both timings win over dangling-`@`.
                    if !suffix.is_empty()
                        && let Some((_, timing_text)) = timing.as_ref()
                    {
                        let sigil = "=";
                        let drop_text = drop
                            .as_ref()
                            .map(|(_, text)| text.as_str())
                            .unwrap_or("");
                        let effective = if !timing_text.is_empty() {
                            timing_text.as_str()
                        } else {
                            suffix.as_str()
                        };
                        return Err(start_timing_twice_unnamed_error(
                            token_text, sigil, effective, drop_text,
                        ));
                    }
                    // A broken drop list reports its own error first; a
                    // dangling separator with extra text falls through to
                    // the no-spaces hint or the shape error, like closes.
                    if let Some((drop_offset, after_tilde)) = drop.as_ref() {
                        let offset =
                            start_drop_offset(parent_line, *drop_offset);
                        if let Err(error) =
                            lex_start_drop(after_tilde, offset, token_text)
                        {
                            return Err(error.message);
                        }
                        // Valid or dangling list with extra text or child
                        // lines: the no-spaces hint wins when the spaceless
                        // join lexes, else the existing shape error.
                        let nospace: String =
                            parent_trimmed.split_whitespace().collect();
                        if spaceless_start_drop_is_valid(&nospace) {
                            return Err(start_drop_no_spaces_error());
                        }
                    } else if parent_trimmed.len() > len {
                        let nospace: String =
                            parent_trimmed.split_whitespace().collect();
                        if spaceless_start_drop_is_valid(&nospace) {
                            return Err(start_drop_no_spaces_error());
                        }
                    }
                    return Err(pomodoro_start_shape_error(
                        token_text, &suffix,
                    ));
                }
                return Ok(None);
            }
            // Both timings (`=3~2@4`) are the timing-twice error.
            if !suffix.is_empty()
                && let Some((_, timing_text)) = timing.as_ref()
            {
                let sigil = "=";
                let drop_text =
                    drop.as_ref().map(|(_, text)| text.as_str()).unwrap_or("");
                let effective = if !timing_text.is_empty() {
                    timing_text.as_str()
                } else {
                    suffix.as_str()
                };
                let token_text = parent_trimmed;
                return Err(start_timing_twice_unnamed_error(
                    token_text, sigil, effective, drop_text,
                ));
            }
            if let Some(error) = close_shaped_plus_start_error(parent_trimmed) {
                return Err(error);
            }
            // Suffix errors win over the drop list; the effective `<X>`
            // (leading or `@`) is validated.
            let effective = effective_start_timing(&suffix, &timing);
            let mut spec = parse_pomodoro_start_suffix(&effective)?;
            if let Some((drop_offset, after_tilde)) = drop.as_ref() {
                let token_text = parent_trimmed;
                spec.drop = lex_start_drop_for_execution(
                    parent_line,
                    token_text,
                    *drop_offset,
                    after_tilde,
                )?;
            }
            if forced_route.is_some() || forced_section.is_some() {
                return Err(POMODORO_START_FORCED_ERROR.to_string());
            }
            let raw = parent_trimmed.to_string();
            Ok(Some(parsed_capture_item_outcome(
                item,
                ParsedCaptureText {
                    body: raw,
                    clip: None,
                    route: None,
                    kind: CaptureKind::PomodoroStart {
                        spec,
                        pomodoro_name: None,
                        pomodoro_name_is_literal: false,
                    },
                    scheduled_offset: None,
                    priority_level: None,
                    fresh: None,
                    task_tags: Vec::new(),
                    snooze: None,
                    sub_bullets: Vec::new(),
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    type_marker: None,
                    merge_in: None,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                },
                Vec::new(),
                None,
            )))
        }
    }
}

/// Existing-task refusal for a reserved agent request tag at an item edge:
/// capture cannot write the tag onto the selected task's line.
fn agent_tag_existing_task_error() -> String {
    "capture writes agent request tags only on new tasks; edit the task line to add #agent"
        .to_string()
}
