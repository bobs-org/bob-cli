//! Core editor line, global, and item parsing.

use std::collections::HashSet;

use super::dependencies::*;
use super::draft::*;
use super::draft_refs::{
    existing_task_title, short_title, DraftDiagnostic, DraftItemTarget,
    DraftProject, DraftRefKind, DraftRefUse, DraftTargetTable,
};
use super::editor_classify::*;
use super::editor_model::*;
use super::editor_pomodoro::*;
use super::line::*;
use super::markers::*;
use super::model::*;
use super::move_bullet::MoveBulletHit;
use super::move_bullet::MoveBulletInvalid;
use super::notebook::NotebookRoutePolicy;
use super::project_relationships::{
    assign_row_relationships, parent_line_relationships, relationship_owner,
    MisplacedReason, MISPLACED_PROJECT_RELATIONSHIP_CODE,
};
use super::project_tasks::*;
use super::req_bullets::{
    checkbox_range, invalid_child_line_message, is_deep_placeholder_row,
    LevelGate as ReqLevelGate, ReqHost, ReqLine,
    FREE_LEVELS as REQ_FREE_LEVELS, LIST_FREE_LEVELS as REQ_LIST_FREE_LEVELS,
};
use super::todo_marks::{
    holds_marker_word, without_front, CopiedLine, CopiedSlice,
};
use super::tokens::*;
use crate::native::idea_notes::HOLDS_NO_CAPTURES_CODE;
use crate::native::task_tags::TaskTagCatalog;
use crate::native::url_routing::{classify_token, RoutingEntry};

/// Remap one physical line's own tokenizer output into the original
/// multi-line text's byte offsets, so every span an editor receives always
/// indexes the raw text the user is looking at.
pub(crate) fn tokenize_line_with_spans<'a>(
    line: &RawLine<'a>,
) -> Vec<Token<'a>> {
    let tokens = tokenize_with_spans(line.text)
        .into_iter()
        .map(|token| Token {
            text: token.text,
            start: token.start + line.start,
            end: token.end + line.start,
        })
        .collect();
    // A spaced `#"…"` literal merges into the leading marker token so the
    // name lexes whole in execution, the editor, and completion alike.
    super::pomodoro_literal::merge_leading_literal_token(line, tokens)
}

fn is_valid_drawer_section(section: &str) -> bool {
    if section.is_empty() {
        return true;
    }
    if section.ends_with('!')
        && !section.starts_with('"')
        && !section.starts_with('“')
    {
        return false;
    }
    if section.starts_with('"') || section.starts_with('“') {
        use super::pomodoro_literal::{
            lex_exact_name_after_hash, opens_exact_name,
        };
        if !opens_exact_name(section) {
            return false;
        }
        let Some(lex) = lex_exact_name_after_hash(section, section.len())
        else {
            return false;
        };
        if !lex.complete {
            return true;
        }
        let Some(canonical) =
            crate::native::capture_drawers::normalize_drawer_literal(
                &lex.decoded,
            )
        else {
            return false;
        };
        let _ = canonical;
        return section.len() == lex.literal_len;
    }
    crate::native::capture_drawers::is_drawer_slug(section)
}

/// One physical line's marker resolution for the editor: its remaining body
/// text, the marker it resolved (if any), the terminal schedule/priority/
/// clipboard spans it carries, and any diagnostics raised along the way.
pub(super) struct LineEditorParse<'a> {
    pub(super) body: String,
    /// The remaining body tokens with original-draft byte offsets, in
    /// source order. The task-ID post-pass reads the last entry to span
    /// the ` :id` / ` ^id` token exactly.
    pub(super) body_tokens: Vec<Token<'a>>,
    /// Where `body` was copied from. Empty unless the line holds the word
    /// `TODO`.
    pub(super) copied: Vec<CopiedSlice>,
    /// A trailing-run task ID stripped before marker extraction, so the
    /// spans above never cover it. `None` on lines that take no ID.
    pub(super) stripped_task_id: Option<StrippedTaskId<'a>>,
    /// The `^` token that ends a child line, for the caller to settle once
    /// the item's shape is known. It stays in `body` unless it was stripped.
    pub(super) row_id: Option<RowBlockId>,
    pub(super) marker: Option<MarkerParse>,
    pub(super) marker_text: Option<String>,
    pub(super) declarations: Vec<Token<'a>>,
    pub(super) terminal_spans: Vec<Span>,
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) has_destination_marker: bool,
    /// Dependency modifiers stripped from this line's marker runs.
    pub(super) dependencies: LineDependencies,
}

/// Resolve one line's already offset-tagged tokens exactly like
/// `parse_for_editor` resolved its single line before this module became
/// line-aware. `leading` allows a first-token route to win and must only be
/// set for the parent line.
fn diagnose_empty_child_task_directives(
    occurrences: &[super::directive::DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
    line_number: usize,
    diagnostics: &mut Vec<Diagnostic>,
    tag_catalog: &TaskTagCatalog,
) {
    if !super::directive::line_has_task_occurrence(
        occurrences,
        line_start,
        line_end,
    ) {
        return;
    }
    let mut markers = TerminalMarkers::default();
    let (_, errors) = super::directive::apply_line_task_directives(
        &mut markers,
        occurrences,
        line_start,
        line_end,
        true,
        tag_catalog,
    );
    // An incomplete `%o` / `%o:` is a need, which the item-level directive
    // pass reports; it still claims the line, so no empty-child error.
    for error in errors.iter().filter(|error| {
        error.code != super::directive::INCOMPLETE_TASK_TAG_CODE
    }) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: error.code,
            message: error.message.clone(),
            range: Some((error.span.start, error.span.end)),
            rewrite: error.rewrite(),
        });
    }
    if errors.is_empty() {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "empty_child_after_markers",
            message: empty_child_after_markers_error(line_number),
            range: Some((line_start, line_end)),
            rewrite: None,
        });
    }
}

pub(super) fn parse_editor_line<'a>(
    tokens: Vec<Token<'a>>,
    line_text: &str,
    line_base: usize,
    leading: bool,
    strip_task_id: bool,
) -> LineEditorParse<'a> {
    // No directive occurrences, so the task-tag catalog is never read.
    parse_editor_line_with(
        tokens,
        line_text,
        line_base,
        leading,
        strip_task_id,
        &[],
        false,
        None,
        TaskTagCatalog::builtin_ref(),
    )
}

pub(super) fn parse_editor_line_with<'a>(
    mut tokens: Vec<Token<'a>>,
    line_text: &str,
    line_base: usize,
    leading: bool,
    strip_task_id: bool,
    occurrences: &[super::directive::DirectiveOccurrence],
    child_line: bool,
    priority_level_count: Option<u32>,
    tag_catalog: &TaskTagCatalog,
) -> LineEditorParse<'a> {
    let declarations = take_global_declarations(&mut tokens);
    // Dependency modifiers interleave with destination,
    // schedule/priority, and `%` directives in either order, so they leave
    // the token stream before terminal-marker extraction and marker
    // selection see it. The remaining tokens resolve exactly like a draft
    // without them.
    let (stripped, dependencies) =
        extract_line_dependencies(tokens, line_text, line_base, leading);
    tokens = stripped;
    // Task-bullet IDs (` :id` / ` ^id`) may sit anywhere in the trailing
    // marker run, so the ID leaves before marker extraction and
    // schedule/priority markers behind it still resolve.
    let stripped_task_id = if strip_task_id {
        strip_trailing_task_id(&mut tokens)
    } else {
        None
    };
    let row_id = if !child_line {
        None
    } else if strip_task_id {
        stripped_task_id
            .as_ref()
            .and_then(super::row_ids::row_block_id)
    } else {
        super::row_ids::trailing_caret(&tokens)
            .as_ref()
            .and_then(super::row_ids::row_block_id)
    };
    let (mut markers, marker_spans) =
        extract_terminal_markers_with(&mut tokens, priority_level_count);
    let mut terminal_spans: Vec<Span> = marker_spans
        .into_iter()
        .map(|(kind, start, end)| Span {
            start,
            end,
            kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        })
        .collect();
    let line_end = line_base + line_text.len();
    let (task_spans, task_errors) =
        super::directive::apply_line_task_directives(
            &mut markers,
            occurrences,
            line_base,
            line_end,
            child_line,
            tag_catalog,
        );
    terminal_spans.extend(task_spans.into_iter().map(|(kind, start, end)| {
        Span {
            start,
            end,
            kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        }
    }));
    terminal_spans.extend(dependencies.spans.iter().cloned());

    let mut diagnostics = Vec::new();
    diagnostics.extend(retired_marker_diagnostics(&markers));
    for error in task_errors {
        // An incomplete `%o` / `%o:` is an editor need, not an error: the
        // item-level directive pass reports it.
        if error.code == super::directive::INCOMPLETE_TASK_TAG_CODE {
            continue;
        }
        let rewrite = error.rewrite();
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: error.code,
            message: error.message,
            range: Some((error.span.start, error.span.end)),
            rewrite,
        });
    }
    // A bare `%z` claims the snooze slot but names no time: keep the span
    // and teach the value instead of failing the whole line.
    if let Some(intent) = markers.snooze.as_ref()
        && intent.is_bare()
        && let Some((start, end)) = intent.span
    {
        let token_text = line_text
            .get(start.saturating_sub(line_base)..end.saturating_sub(line_base))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or("%z");
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: super::snooze::INCOMPLETE_SNOOZE_CODE,
            message: super::snooze::incomplete_snooze_error(token_text),
            range: Some((start, end)),
            rewrite: None,
        });
    }

    // The recognized `@...` token leaves the body exactly like execution
    // drops it before joining the remaining tokens with single spaces.
    let selected = select_marker_token(&tokens, leading);
    let has_destination_marker = selected.is_some();
    let marker_index = selected.as_ref().map(|(index, _)| *index);
    let marker_text =
        selected.as_ref().and_then(|(index, parse)| match parse {
            TokenParse::Marker(_) => Some(tokens[*index].text.to_string()),
            TokenParse::Invalid(_) => None,
        });
    let body_tokens: Vec<Token<'_>> = tokens
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != marker_index)
        .map(|(_, token)| *token)
        .collect();
    // A consumed `\&`/`\*`/`\$` escape leaves the visible marker in task
    // text. Priority unescaping only applies in the terminal region.
    let keeps_source = holds_marker_word(line_text);
    let mut copied = Vec::new();
    let mut body = String::new();
    for (index, token) in body_tokens.iter().enumerate() {
        if index > 0 {
            body.push(' ');
        }
        let text = unescape_dependency_text(
            token.text,
            token.start,
            &dependencies.escapes,
        );
        let text = unescape_priority_text(
            &text,
            Some((token.start, token.end)),
            &markers.priority_escapes,
        );
        if keeps_source {
            // An escape only ever drops the front of its token.
            copied.push(CopiedSlice {
                at: body.len(),
                start: token.end - text.len(),
                end: token.end,
            });
        }
        body.push_str(&text);
    }

    // `%o:<tag>` duplicate and conflict refusals against the tags the
    // owning line already carries use its writable body, matching the vault
    // read (code spans and Markdown links ignored, child lines never
    // count). Child-line and same-line directive duplicates already
    // reported via `apply_line_task_directives`; only report the line's
    // existing tags here. On `@route+id` the tag goes on that task, so the
    // note's own words never conflict with it.
    let tags_an_existing_task = marker_text
        .as_deref()
        .is_some_and(|text| text.contains('+') && !text.ends_with('!'))
        && matches!(
            &selected,
            Some((_, TokenParse::Marker(marker)))
                if marker.mode == EditorMode::SubBullet
                    && marker.block_id.is_some()
        );
    if !child_line && !tags_an_existing_task {
        for occurrence in occurrences.iter() {
            let span = occurrence.span();
            if span.start < line_base || span.end > line_end {
                continue;
            }
            if let Some(error) = super::directive::task_tag_line_error(
                &body,
                occurrence,
                false,
                tag_catalog,
            ) {
                // The line-error helpers also cover the child-line case,
                // already reported above; skip it here to avoid doubles.
                if error.code == "unknown_directive" {
                    continue;
                }
                let rewrite = error.rewrite();
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: error.code,
                    message: error.message,
                    range: Some((error.span.start, error.span.end)),
                    rewrite,
                });
            }
        }
    }

    let marker = match selected {
        Some((_, TokenParse::Marker(mut marker))) => {
            if let Some(diagnostic) = marker.diagnostic.take() {
                diagnostics.push(diagnostic);
            }
            Some(marker)
        }
        Some((_, TokenParse::Invalid(diagnostic))) => {
            diagnostics.push(diagnostic);
            None
        }
        None => None,
    };

    LineEditorParse {
        body,
        body_tokens,
        copied,
        stripped_task_id,
        row_id,
        marker,
        marker_text,
        declarations,
        terminal_spans,
        diagnostics,
        has_destination_marker,
        dependencies,
    }
}

/// Remember where one line's text was copied from, when the line kept that.
/// Call it in draft order: the item's own text, then each child.
fn keep_copied_line(
    lines: &mut Vec<CopiedLine>,
    child: Option<usize>,
    slices: Vec<CopiedSlice>,
) {
    if !slices.is_empty() {
        debug_assert!(lines.last().is_none_or(|last| last.child < child));
        lines.push(CopiedLine { child, slices });
    }
}

/// Remember the literal text a `\<` put back at the end of the item's own
/// line, which ends at `line_end` in the draft.
fn keep_literal_tail(item: &mut EditorItemParse, line_end: usize, tail: &str) {
    let slice = CopiedSlice {
        at: item.body.len() - tail.len(),
        start: line_end - tail.len(),
        end: line_end,
    };
    // The item's own text comes before its children.
    match item.copied_lines.first_mut() {
        Some(line) if line.child.is_none() => line.slices.push(slice),
        _ => {
            let line = CopiedLine {
                child: None,
                slices: vec![slice],
            };
            item.copied_lines.insert(0, line);
        }
    }
}

/// Track which item-wide marker slots earlier lines already resolved, so
/// a later line that resolves the same slot becomes a diagnostic instead of
/// silently overriding or being silently dropped.
#[derive(Default)]
pub(super) struct SeenMarkers {
    pub(super) schedule: bool,
    pub(super) priority: bool,
    pub(super) clip: bool,
    pub(super) route: bool,
    pub(super) type_marker: bool,
    pub(super) snooze: bool,
    pub(super) fresh: bool,
    /// Lowercased names of task-tag directives already seen.
    pub(super) task_tags: Vec<String>,
    directives: Vec<bool>,
}

impl SeenMarkers {
    pub(super) fn absorb_terminal_spans(
        &mut self,
        spans: &[Span],
        source: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for span in spans {
            if span.kind == SpanKind::Directive {
                let Some(token) = source.get(span.start..span.end) else {
                    continue;
                };
                let Some(index) = super::directive::registry_index(token)
                else {
                    continue;
                };
                if super::directive::registry()[index].scope
                    != super::directive::DirectiveScope::Item
                {
                    continue;
                }
                if self.directives.len() <= index {
                    self.directives.resize(index + 1, false);
                }
                if self.directives[index] {
                    diagnostics.push(duplicate_capture_marker_diagnostic(
                        duplicate_marker_error(
                            super::directive::duplicate_label_for_token(
                                super::directive::registry()[index].token,
                            ),
                        ),
                        (span.start, span.end),
                    ));
                }
                self.directives[index] = true;
                continue;
            }
            if span.kind == SpanKind::TaskTag {
                let Some(name) = source.get(span.start..span.end) else {
                    continue;
                };
                let name = name.to_ascii_lowercase();
                if self.task_tags.contains(&name) {
                    diagnostics.push(duplicate_capture_marker_diagnostic(
                        duplicate_marker_error(
                            &super::directive::task_tag_duplicate_label(
                                &super::directive::task_tag_token(&name),
                            ),
                        ),
                        (span.start, span.end),
                    ));
                } else {
                    self.task_tags.push(name);
                }
                continue;
            }
            let seen = match span.kind {
                SpanKind::Schedule => &mut self.schedule,
                SpanKind::Priority => &mut self.priority,
                SpanKind::Snooze => &mut self.snooze,
                SpanKind::Fresh => &mut self.fresh,
                _ => continue,
            };
            if *seen {
                diagnostics.push(duplicate_capture_marker_diagnostic(
                    duplicate_marker_error(terminal_marker_label(span.kind)),
                    (span.start, span.end),
                ));
            }
            *seen = true;
        }
    }

    pub(super) fn absorb_route(
        &mut self,
        range: Option<(usize, usize)>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let already_seen = self.route;
        if already_seen && let Some(range) = range {
            diagnostics.push(duplicate_capture_marker_diagnostic(
                duplicate_marker_error("route/mode marker (@route or #)"),
                range,
            ));
        }
        self.route = true;
        !already_seen
    }

    /// Track a type marker token: the first one claims the item, and every
    /// later one is a duplicate with the execution teaching copy.
    pub(super) fn absorb_type_marker(
        &mut self,
        range: (usize, usize),
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if self.type_marker {
            diagnostics.push(duplicate_capture_marker_diagnostic(
                duplicate_marker_error("type marker (#<type>)"),
                range,
            ));
        }
        self.type_marker = true;
    }
}

pub(super) fn terminal_marker_label(kind: SpanKind) -> &'static str {
    match kind {
        SpanKind::Schedule => "directive (%s)",
        SpanKind::Priority => "directive (%p)",
        SpanKind::Fresh => "directive (%f)",
        SpanKind::Snooze => super::snooze::SNOOZE_MARKER_LABEL,
        SpanKind::Directive => "directive (%c)",
        _ => "capture marker",
    }
}

/// The mixed-order guard: a `%o:` token that stays task text only because
/// raw reserved tags follow it (`Review %o:agent #off`) gets an error whose
/// rewrite moves it past them. Strict capture refuses the same tokens.
fn attach_misplaced_task_tag_diagnostics(
    raw_item: &CaptureItem<'_>,
    parsed: &mut EditorItemParse,
    sase_blocks: bool,
) {
    for misplaced in super::directive::misplaced_task_tags_in_raw_item_with_sase(
        raw_item,
        sase_blocks,
    ) {
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: super::directive::MISPLACED_TASK_TAG_CODE,
            message: misplaced.message,
            range: Some((misplaced.span.start, misplaced.span.end)),
            rewrite: Some(misplaced.rewrite),
        });
    }
}

fn retarget_line_owned_editor_clip_duplicates(
    item: &CaptureItem<'_>,
    parsed: &mut EditorItemParse,
    sase_blocks: bool,
) {
    parsed.diagnostics.retain(|diagnostic| {
        diagnostic.code != "duplicate_capture_marker"
            || !diagnostic.message.contains("directive (%c)")
    });
    let occurrences =
        super::directive::collect_item_with_sase(item, sase_blocks);
    for line in &item.lines {
        if let Err((message, _, span)) =
            super::directive::refuse_same_line_clip_duplicate(
                &occurrences,
                line.raw.start,
                line.raw.end,
            )
        {
            if matches!(
                parsed.mode,
                EditorMode::RecordNote | EditorMode::RecordUpdate
            ) && parsed.spans.iter().any(|field| {
                field.kind == SpanKind::RecordFieldValue
                    && field.start <= span.start
                    && span.end <= field.end
            }) {
                continue;
            }
            parsed.diagnostics.push(duplicate_capture_marker_diagnostic(
                message,
                (span.start, span.end),
            ));
        }
    }
}

/// Line-owned `%c` site refusals the shared resolver owns: a textless
/// requirement, a slot with nested children, a task-minting list bullet,
/// and a list-header site. Permanent-context refusals already carry their
/// own editor diagnostics, and same-line duplicates are retargeted per
/// line above, so this pass runs only when no error diagnostic exists
/// yet. Execution reports the first refusal; the editor reports each
/// offending site so every caret's `%` menu carries its own sentence.
///
/// A non-list parent slot is unreachable for complete items (an empty
/// parent body is missing text, a clipboard-notes link, or a refused
/// list header), so the parent arm only judges list bullets, mirroring
/// the expanded item's own refusal. A child slot under a project note
/// or pomodoro task cannot be built through any complete editor shape
/// without tripping that shape's own refusal first.
fn attach_line_owned_clip_site_diagnostics(
    raw_item: &CaptureItem<'_>,
    parsed: &mut EditorItemParse,
    sase_blocks: bool,
) {
    if parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return;
    }
    let occurrences =
        super::directive::collect_item_with_sase(raw_item, sase_blocks);
    let Some(parent) = raw_item.lines.first() else {
        return;
    };
    let parent_clip = super::clip_placement::clip_request_in_range(
        &occurrences,
        parent.raw.start,
        parent.raw.end,
    );
    if parsed.mode == EditorMode::PomodoroPast
        && parsed
            .pomodoro_past
            .as_ref()
            .is_some_and(|spec| !spec.links.is_empty())
        && parent_clip.is_some()
    {
        let range = clip_token_range_on_site(
            parsed,
            raw_item.source,
            &super::clip_placement::ClipLineSite {
                role: super::clip_placement::ClipLineRole::Parent,
                depth: 0,
                source: super::model::ClipSourceIdentity {
                    line: parent.line_number,
                    start: parent.raw.start,
                    end: parent.raw.end,
                    ordinal: 0,
                },
                request: parent_clip.clone(),
                text: parsed.body.clone(),
                is_slot: false,
                is_checkbox: false,
                has_nested_children: false,
                is_move: false,
            },
        );
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "clip_on_all_link_tail",
            message: super::clip_placement::clip_on_all_link_tail_error(),
            range,
            rewrite: Some(super::clip_placement::all_link_tail_clip_rewrite(
                parent.raw.text,
                parent.raw.start,
            )),
        });
        return;
    }
    if let Some(message) = apply_editor_parent_close_clip(
        parsed,
        parent_clip.clone(),
        parent.line_number,
        parent.raw.start,
        parent.raw.end,
        parent.raw.text,
    ) {
        let range = clip_token_range_on_site(
            parsed,
            raw_item.source,
            &super::clip_placement::ClipLineSite {
                role: super::clip_placement::ClipLineRole::Parent,
                depth: 0,
                source: super::model::ClipSourceIdentity {
                    line: parent.line_number,
                    start: parent.raw.start,
                    end: parent.raw.end,
                    ordinal: 0,
                },
                request: parent_clip.clone(),
                text: parsed.body.clone(),
                is_slot: true,
                is_checkbox: false,
                has_nested_children: false,
                is_move: false,
            },
        );
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "invalid_pomodoro_close",
            message,
            range,
            rewrite: None,
        });
        return;
    }
    let log = parsed
        .pomodoro_close
        .as_ref()
        .map(|spec| spec.log.as_slice())
        .or_else(|| {
            parsed
                .pomodoro_past
                .as_ref()
                .map(|spec| spec.close.log.as_slice())
        });
    let sites = if let Some(log) = log {
        super::clip_placement::collect_work_log_clip_sites(
            parent.line_number,
            parent.raw.start,
            parent.raw.end,
            &parsed.body,
            parent_clip.clone(),
            log,
        )
    } else {
        super::clip_placement::collect_clip_line_sites(
            parent.line_number,
            parent.raw.start,
            parent.raw.end,
            &parsed.body,
            parent_clip.clone(),
            super::item::parent_is_clip_list_header(raw_item),
            &parsed.sub_bullets,
        )
    };
    let is_project_note = matches!(
        parsed.mode,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
    );
    for site in &sites {
        if site.request.is_none() {
            continue;
        }
        let Some(range) =
            clip_token_range_on_site(parsed, raw_item.source, site)
        else {
            continue;
        };
        let refusal = if is_project_note
            && (site.role == super::clip_placement::ClipLineRole::Parent
                || site.role == super::clip_placement::ClipLineRole::ListHeader)
        {
            (
                "invalid_project_note",
                super::clip_placement::project_parent_clip_error(
                    parsed.route.as_deref(),
                ),
            )
        } else if is_project_note && site.is_move {
            (
                "move_bullet_clip",
                super::clip_placement::move_bullet_clip_error(),
            )
        } else if is_project_note
            && site.is_slot
            && site.role == super::clip_placement::ClipLineRole::Slot
            && site.depth <= 1
        {
            (
                "task_minting_slot",
                super::clip_placement::task_minting_slot_error(),
            )
        } else if site.role == super::clip_placement::ClipLineRole::ListHeader {
            // Personalized teaching copy naming the header, identical to
            // the resolver and the item parser.
            let header_text = raw_item
                .lines
                .first()
                .map(|line| {
                    line.raw.text.split_whitespace().next().unwrap_or("")
                })
                .unwrap_or("");
            (
                "list_header_marker",
                super::clip_placement::list_header_clip_error_for(header_text),
            )
        } else if site.role == super::clip_placement::ClipLineRole::Parent {
            // A note-less existing-task header files clip notes on the
            // task after the authored notes; it is not a slot.
            let header_files_notes = matches!(
                parsed.mode,
                EditorMode::SubBullet | EditorMode::PomodoroLink
            ) && parsed.pomodoro_close.is_none();
            if site.is_slot && site.has_nested_children && !header_files_notes {
                (
                    "slot_with_children",
                    super::clip_placement::slot_with_children_error(),
                )
            } else if parsed
                .list
                .as_ref()
                .is_some_and(|list| list.kind == super::model::ListKind::Tasks)
                && site.is_slot
                && !matches!(
                    parsed.mode,
                    EditorMode::NotebookNote
                        | EditorMode::NotebookSubNote
                        | EditorMode::NotebookCreate
                )
            {
                (
                    "task_minting_slot",
                    super::clip_placement::task_minting_slot_error(),
                )
            } else {
                continue;
            }
        } else if site.is_checkbox
            && site
                .text
                .trim()
                .trim_start_matches(['[', ']', ' '])
                .is_empty()
        {
            (
                "empty_requirement",
                super::clip_placement::textless_requirement_clip_error(),
            )
        } else if site.is_slot && site.has_nested_children {
            (
                "slot_with_children",
                super::clip_placement::slot_with_children_error(),
            )
        } else {
            continue;
        };
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: refusal.0,
            message: refusal.1,
            range: Some(range),
            rewrite: None,
        });
    }
}

/// Say that each `%c[N][!]*` of an otherwise valid item was never expanded.
/// An item with an error keeps only that error, as capture reports it.
fn attach_pending_clip_diagnostics(parsed: &mut EditorItemParse, raw: &str) {
    if parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return;
    }
    let pending = parsed
        .spans
        .iter()
        .filter(|span| span.kind == SpanKind::Directive)
        .filter_map(|span| {
            let token = raw.get(span.start..span.end)?;
            super::directive::is_pending_clip_token(token).then(|| Diagnostic {
                severity: Severity::Error,
                code: super::directive::CLIP_NOT_EXPANDED_CODE,
                message: super::directive::clip_not_expanded_error(token),
                range: Some((span.start, span.end)),
                rewrite: None,
            })
        })
        .collect::<Vec<_>>();
    parsed.diagnostics.extend(pending);
}

fn apply_editor_parent_close_clip(
    parsed: &mut EditorItemParse,
    parent_clip: Option<super::model::ClipRequest>,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_raw: &str,
) -> Option<String> {
    let clip = parent_clip.clone()?;
    let spec = if let Some(spec) = parsed.pomodoro_close.as_mut() {
        spec
    } else if let Some(past) = parsed.pomodoro_past.as_mut() {
        if !past.links.is_empty() {
            return None;
        }
        &mut past.close
    } else {
        return None;
    };
    let default_index = super::close_log::default_log_index_with_all(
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
            super::model::CloseLogOrigin::Inline { .. }
                | super::model::CloseLogOrigin::InlineStar { .. }
        )
    });
    if needs_slot && default_index.is_none() {
        let (listed, completed) = super::close_log::not_worked_suggestions(
            1,
            spec.in_progress.as_deref(),
            &spec.park,
            &spec.complete,
            &spec.drop,
        );
        return Some(super::markers::close_inline_no_default_error(
            &spec.raw, &listed, &completed,
        ));
    }
    super::close_log::attach_inline_close_clip(
        &mut spec.log,
        Some(clip),
        parent_line,
        parent_start,
        parent_end,
        parent_raw,
        &spec.raw,
        default_index,
    );
    None
}

/// The `%c` token span covering one clip site's line, so the `%` menu
/// probe lands on this site's own sentence.
fn clip_token_range_on_site(
    parsed: &EditorItemParse,
    source: &str,
    site: &super::clip_placement::ClipLineSite,
) -> Option<(usize, usize)> {
    parsed.spans.iter().find_map(|span| {
        if span.kind != SpanKind::Directive
            || span.start < site.source.start
            || span.end > site.source.end
        {
            return None;
        }
        let token = source.get(span.start..span.end)?;
        super::clip_placement::is_clip_token(token)
            .then_some((span.start, span.end))
    })
}

pub(super) fn duplicate_capture_marker_diagnostic(
    message: String,
    range: (usize, usize),
) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code: "duplicate_capture_marker",
        message,
        range: Some(range),
        rewrite: None,
    }
}

/// Parse in-progress, possibly multi-line capture text for a live editor.
///
/// Unlike [`parse_capture_text_with_options`] this never fails: an
/// incomplete interactive marker (`@`, `@#`, `@route#`, `@:`, `@route:`,
/// `@route:id#`, `@route:#name`, `@^`, `@route^`, `@+`, `@route+`, `@@`,
/// `@@route`, and their legacy `@!` aliases) is a valid editing state,
/// and an invalid marker component -- or line shape -- becomes a diagnostic
/// instead of an error. Tokenization, terminal marker extraction, and
/// marker classification all run through the same functions `bob capture`
/// executes with; `mode`/`route`/`section`/`block_id`/`needs` describe
/// whichever line resolved a marker first, exactly like `bob capture`
/// prefers the first line's leading form and later lines only compose
/// trailing markers, while `sub_bullets` reports every other authored
/// child's normalized body in source order. A `@@` declaration is metadata,
/// not body text; items inherit it unless they have a local destination
/// marker.
pub(crate) fn parse_for_editor(raw_text: &str) -> EditorParse {
    parse_for_editor_with(raw_text, &EditorParseOptions::routing_off())
}

/// Split a draft into its items, and say whether it is a template.
fn split_editor_draft<'a>(
    raw_text: &'a str,
    options: &EditorParseOptions<'_>,
) -> (CaptureDraft<'a>, bool) {
    // Template rows are never split by headers, and a header in the
    // template body is refused outright.
    let template_draft = super::template::analyze_for_capture_with_sase(
        raw_text,
        options.record_policy,
        options.sase_blocks,
    )
    .directive
    .is_some();
    let draft = if options.sase_blocks {
        super::draft::split_capture_draft_with_sase_blocks(
            raw_text,
            !template_draft,
        )
    } else if template_draft {
        split_capture_draft_no_lists(raw_text)
    } else {
        split_capture_draft(raw_text)
    };
    (draft, template_draft)
}

pub(crate) fn parse_for_editor_with(
    raw_text: &str,
    options: &EditorParseOptions<'_>,
) -> EditorParse {
    let (draft, template_draft) = split_editor_draft(raw_text, options);
    let mut global_spans = Vec::new();
    let mut global_diagnostics = Vec::new();
    let peeked_global = super::draft::peek_editor_global_route_with_sase(
        &draft,
        options.sase_blocks,
    );
    let options = EditorParseOptions {
        has_global_destination: options.has_global_destination
            || peeked_global.is_some()
            || !draft.declarations.is_empty(),
        global_route: peeked_global.as_deref().or(options.global_route),
        ..*options
    };
    let mut item_outcomes = draft
        .items
        .iter()
        .map(|item| parse_editor_item_top(item, &options))
        .collect::<Vec<_>>();
    for (raw_item, outcome) in draft.items.iter().zip(item_outcomes.iter_mut())
    {
        retarget_line_owned_editor_clip_duplicates(
            raw_item,
            &mut outcome.item,
            options.sase_blocks,
        );
        attach_line_owned_clip_site_diagnostics(
            raw_item,
            &mut outcome.item,
            options.sase_blocks,
        );
        attach_pending_clip_diagnostics(&mut outcome.item, raw_text);
        attach_misplaced_task_tag_diagnostics(
            raw_item,
            &mut outcome.item,
            options.sase_blocks,
        );
    }
    if template_draft {
        for (raw_item, outcome) in
            draft.items.iter().zip(item_outcomes.iter_mut())
        {
            let Some(first) = raw_item.lines.first() else {
                continue;
            };
            let Some(detected) = detect_list_header(&first.raw) else {
                continue;
            };
            let list = ListContext {
                kind: detected.kind,
                route: detected.route,
                section: detected.section,
                header_line: first.line_number,
                position: 0,
                count: 0,
                exact: detected.exact,
                header_start: first.raw.start,
                header_end: first.raw.end,
                ownerless: false,
                has_section_hash: detected.has_section_hash,
            };
            outcome.item = list_refusal_item(
                raw_item,
                &list,
                Some(("template_list", super::draft::template_list_error())),
                Some((first.raw.start, first.raw.end)),
            )
            .item;
        }
    }
    // A second `- ^^` anywhere in the draft names the first line, across
    // items. Per-item duplicates already diagnosed above.
    {
        let mut first_choice_line: Option<usize> = None;
        for outcome in &mut item_outcomes {
            // Collect second-choice ranges first to avoid borrowing the
            // outcome while pushing its diagnostic.
            let mut second_ranges: Vec<(usize, usize)> = Vec::new();
            for sub_bullet in &outcome.item.sub_bullets {
                let Some(choice) = sub_bullet.move_choice.as_ref() else {
                    continue;
                };
                let line = raw_text[..choice.range.0.min(raw_text.len())]
                    .matches('\n')
                    .count()
                    + 1;
                if first_choice_line.is_some() {
                    second_ranges.push(choice.range);
                } else {
                    first_choice_line = Some(line);
                }
            }
            for range in second_ranges {
                let first = first_choice_line.unwrap_or(1);
                outcome.item.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "move_choice_duplicate",
                    message: super::move_bullet::move_choice_duplicate_error(
                        first,
                    ),
                    range: Some(range),
                    rewrite: None,
                });
            }
        }
    }
    attach_list_duplicate_id_diagnostics(&mut item_outcomes);
    attach_second_answer_diagnostic(&mut item_outcomes);
    let record_intents = draft
        .items
        .iter()
        .zip(item_outcomes.iter())
        .filter_map(|(raw_item, outcome)| {
            (outcome.item.mode == EditorMode::RecordNote
                || outcome.item.mode == EditorMode::RecordUpdate)
                .then(|| {
                    super::record::classify_record_item(
                        raw_item,
                        options.record_policy,
                    )
                })
                .flatten()
                .and_then(|claim| match claim {
                    super::record::RecordClaim::Note(intent) => {
                        Some((outcome.item.index, intent))
                    }
                    super::record::RecordClaim::Refused { .. } => None,
                })
        })
        .collect::<Vec<_>>();
    let transfers = draft
        .items
        .iter()
        .zip(item_outcomes.iter())
        .filter_map(|(raw_item, outcome)| {
            matches!(
                outcome.item.mode,
                EditorMode::TaskMove | EditorMode::TaskMerge
            )
            .then(|| editor_transfer_item(raw_item, &options))
            .flatten()
        })
        .collect::<Vec<_>>();
    let merge_ins = item_outcomes
        .iter()
        .filter_map(|outcome| {
            outcome.item.merge_in.clone().map(|merge_in| {
                super::editor_model::EditorMergeInItem {
                    index: outcome.item.index,
                    merge_in,
                }
            })
        })
        .collect::<Vec<_>>();
    let mut declarations = draft.declarations;
    for outcome in &item_outcomes {
        declarations.extend(outcome.declarations.iter().copied());
    }

    let global_destination = parse_editor_global_declarations(
        &declarations,
        &mut global_spans,
        &mut global_diagnostics,
    );
    attach_idea_note_diagnostics(
        raw_text,
        &mut item_outcomes,
        global_destination.as_ref(),
        &mut global_diagnostics,
        options.notebook_policy,
    );
    // A plain `@@route` upgrades default (routeless) Refs to the global
    // parent; an explicit local `@route` keeps local precedence.
    if let Some(global_ref) = &global_destination {
        for outcome in &mut item_outcomes {
            if outcome.item.mode == EditorMode::Ref
                && outcome.item.route.is_none()
            {
                outcome.item.route = global_ref.route.clone();
            }
        }
    }
    if !declarations.is_empty() && draft.items.is_empty() {
        global_diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "missing_capture_item",
            message: missing_capture_item_error(),
            range: declarations.first().map(|declaration| {
                (declaration.token.start, declaration.token.end)
            }),
            rewrite: None,
        });
    }

    let mut items = item_outcomes
        .into_iter()
        .map(|outcome| outcome.item)
        .collect::<Vec<_>>();
    // Past stacks: maximal runs of consecutive valid Past items. Invalid
    // or unfinished items break runs and never fabricate durations. Pin
    // diagnostics become `invalid_pomodoro_past` diagnostics on the
    // offending item; every other item's parse is unchanged.
    {
        let members: Vec<super::past::PastStackMember<'_>> = items
            .iter()
            .map(|it| {
                if it.mode == EditorMode::PomodoroPast
                    && let Some(spec) = it.pomodoro_past.as_ref()
                {
                    return super::past::PastStackMember {
                        blocks: Some(spec.blocks),
                        edge: spec.segment.as_ref().map(|s| s.edge),
                        segment_raw: spec
                            .segment
                            .as_ref()
                            .map(|s| s.raw.as_str()),
                        raw_token: spec.raw.as_str(),
                    };
                }
                super::past::PastStackMember {
                    blocks: None,
                    edge: None,
                    segment_raw: None,
                    raw_token: "",
                }
            })
            .collect();
        let (stacks, diagnostics) = super::past::compute_past_stacks(&members);
        for (it, st) in items.iter_mut().zip(stacks) {
            if let Some(spec) = it.pomodoro_past.as_mut() {
                spec.stack = st;
            }
        }
        for (idx, message) in diagnostics {
            if let Some(item) = items.get_mut(idx) {
                let range = Some((item.start, item.end));
                item.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_past",
                    message,
                    range,
                    rewrite: None,
                });
                item.pomodoro_past = None;
            }
        }
    }
    if let Some(global) =
        global_destination.as_ref().filter(|global| global.inherit)
    {
        for item in &mut items {
            // Whole-item session operators, `x[<N>][!<M>]` closes
            // (including dangling-separator editing states), `=`/`=<X>`
            // starts, `=<X>#` incomplete named starts (which carry
            // the partial `pomodoro_start` spec), `:` task-link queries,
            // and `!` completion queries are their own mode: a
            // `@@` declaration routes ordinary items in the same draft
            // but never turns an operator, close, start, or query into a task
            // or changes its destination.
            if item.mode == EditorMode::PomodoroAdjust
                || item.mode == EditorMode::TaskMove
                || item.mode == EditorMode::TaskMerge
                || item.mode == EditorMode::PomodoroShift
                || item.mode == EditorMode::PomodoroSplit
                || item.mode == EditorMode::PomodoroMerge
                || item.mode == EditorMode::PomodoroClose
                || item.mode == EditorMode::PomodoroPast
                || item.mode == EditorMode::PomodoroStart
                || item.mode == EditorMode::Ref
                || item.mode == EditorMode::TaskComplete
                || item.mode == EditorMode::TaskSaseBlock
                || item.mode == EditorMode::TaskGoto
                || item.needs == [Need::TaskLink]
                || item.needs == [Need::TaskComplete]
                || item.pomodoro_close.is_some()
                || item.pomodoro_past.is_some()
                || item.pomodoro_start.is_some()
                || item.spans.iter().any(|span| {
                    matches!(
                        span.kind,
                        SpanKind::TransferSource
                            | SpanKind::TransferArrow
                            | SpanKind::TransferDestination
                    )
                })
            {
                continue;
            }
            inherit_editor_global_destination(item, global);
        }
    }
    // Draft-local refs resolve after global inheritance so routes are
    // final; item diagnostics flow into the top-level parse like every
    // other item diagnostic.
    attach_draft_ref_diagnostics(&draft.items, &mut items, &options);
    for item in &mut items {
        settle_editor_row_ids(item);
    }

    let Some(first) = items.first() else {
        let mut spans = global_spans;
        spans.sort_by_key(|span| (span.start, span.end));
        return EditorParse {
            body: String::new(),
            mode: global_destination
                .as_ref()
                .map(|global| global.mode)
                .unwrap_or(EditorMode::Task),
            route: global_destination
                .as_ref()
                .and_then(|global| global.route.clone()),
            section: None,
            block_id: None,
            needs: global_destination
                .as_ref()
                .map(|global| global.needs.clone())
                .unwrap_or_default(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            spans,
            diagnostics: global_diagnostics,
            sub_bullets: Vec::new(),
            items,
            record_intents,
            global_destination,
            targets: Vec::new(),
            transfers,
            merge_ins,
            merge_in: None,
        };
    };

    let body = first.body.clone();
    let mode = first.mode;
    let route = first.route.clone();
    let section = first.section.clone();
    let block_id = first.block_id.clone();
    let needs = first.needs.clone();
    let ref_listen = first.ref_listen;
    let pomodoro_start = first.pomodoro_start.clone();
    let pomodoro_adjust = first.pomodoro_adjust.clone();
    let pomodoro_shift = first.pomodoro_shift.clone();
    let pomodoro_split = first.pomodoro_split.clone();
    let pomodoro_merge = first.pomodoro_merge.clone();
    let pomodoro_close = first.pomodoro_close.clone();
    let pomodoro_past = first.pomodoro_past.clone();
    let dependencies = first.dependencies.clone();
    let blocked_tasks = first.blocked_tasks.clone();
    let relations = first.relations.clone();
    let dependency_target = first.dependency_target.clone();
    let task_complete = first.task_complete.clone();
    let sub_bullets = first.sub_bullets.clone();
    let mut spans = global_spans;
    spans.extend(items.iter().flat_map(|item| item.spans.iter().cloned()));
    let mut diagnostics = global_diagnostics;
    diagnostics.extend(
        items
            .iter()
            .flat_map(|item| item.diagnostics.iter().cloned()),
    );
    spans.sort_by_key(|span| (span.start, span.end));

    let targets = items
        .first()
        .map(|item| item.targets.clone())
        .unwrap_or_default();
    let merge_in = items.first().and_then(|item| item.merge_in.clone());
    EditorParse {
        body,
        mode,
        route,
        section,
        block_id,
        needs,
        ref_listen,
        pomodoro_start,
        pomodoro_adjust,
        pomodoro_shift,
        pomodoro_split,
        pomodoro_merge,
        pomodoro_close,
        pomodoro_past,
        dependencies,
        blocked_tasks,
        relations,
        dependency_target,
        task_complete,
        spans,
        diagnostics,
        sub_bullets,
        items,
        record_intents,
        global_destination,
        targets,
        transfers,
        merge_ins,
        merge_in,
    }
}

fn editor_transfer_item(
    item: &CaptureItem<'_>,
    options: &EditorParseOptions<'_>,
) -> Option<EditorTransferItem> {
    let super::transfer::TransferScan::Valid {
        sources,
        arrow,
        destination,
    } = super::transfer_destination::scan_transfer_item(
        item,
        options.record_policy,
        options.notebook_policy,
    )
    else {
        return None;
    };
    Some(EditorTransferItem {
        index: item.index,
        transfer: EditorTransfer {
            sources: sources
                .into_iter()
                .map(|source| EditorTransferSource {
                    start: source.start,
                    end: source.end,
                    marker: source.marker,
                    route: source.route,
                    block_id: source.block_id,
                })
                .collect(),
            arrow: EditorTransferArrow {
                start: arrow.start,
                end: arrow.end,
            },
            destination: EditorTransferDestination {
                start: destination.start,
                end: destination.end,
                kind: editor_transfer_destination_kind(destination.kind),
                route: destination.route,
                block_id: destination.block_id,
                drawer: destination.drawer,
                section: destination.section,
            },
        },
    })
}

fn editor_transfer_destination_kind(
    kind: super::transfer::TransferDestinationKind,
) -> EditorTransferDestinationKind {
    use super::transfer::TransferDestinationKind as Kind;
    match kind {
        Kind::Note => EditorTransferDestinationKind::Note,
        Kind::Task => EditorTransferDestinationKind::Task,
        Kind::Drawer => EditorTransferDestinationKind::Drawer,
        Kind::Section | Kind::Record => EditorTransferDestinationKind::Section,
        Kind::Notebook => EditorTransferDestinationKind::Notebook,
        Kind::NoteBullet => EditorTransferDestinationKind::NoteBullet,
    }
}

pub(super) fn parse_editor_global_declarations(
    declarations: &[GlobalDeclarationToken<'_>],
    spans: &mut Vec<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<EditorGlobalDestination> {
    let mut effective = None;
    let first_line = declarations
        .first()
        .map(|declaration| declaration.line_number);
    for (index, declaration) in declarations.iter().enumerate() {
        let parsed = match classify_global_token(&declaration.token) {
            TokenParse::Marker(marker) => {
                spans.extend(marker.spans.clone());
                EditorGlobalDestination {
                    start: declaration.token.start,
                    end: declaration.token.end,
                    line: declaration.line_number,
                    mode: marker.mode,
                    route: marker.route,
                    needs: marker.needs,
                    inherit: true,
                }
            }
            TokenParse::Invalid(diagnostic) => {
                diagnostics.push(diagnostic);
                EditorGlobalDestination {
                    start: declaration.token.start,
                    end: declaration.token.end,
                    line: declaration.line_number,
                    mode: EditorMode::Task,
                    route: None,
                    needs: Vec::new(),
                    inherit: false,
                }
            }
        };

        if index == 0 {
            effective = Some(parsed);
        } else {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "duplicate_global_destination",
                message: duplicate_global_destination_error(
                    first_line.expect("first declaration"),
                    declaration.line_number,
                ),
                range: Some((declaration.token.start, declaration.token.end)),
                rewrite: None,
            });
        }
    }
    effective
}

pub(super) fn inherit_editor_global_destination(
    item: &mut EditorItemParse,
    global: &EditorGlobalDestination,
) {
    if item.has_local_destination {
        return;
    }
    if item.mode == EditorMode::NotebookNote
        || item.mode == EditorMode::NotebookSubNote
    {
        return;
    }
    // Dependency needs survive inheritance: the modifiers are item-local
    // even when their dependent comes from the declaration.
    let had_task_dependency_need = item.needs.contains(&Need::TaskDependency);
    let had_blocked_task_need = item.needs.contains(&Need::BlockedTask);
    let had_target_need = item.needs.contains(&Need::DependencyTarget);
    // An unfinished SASE recipe keeps all of its item-local needs in order
    // (after any global route need) and stays incomplete while inheriting the
    // route.
    let has_sase_need = item.needs.iter().any(|need| {
        matches!(
            need,
            Need::SaseBlock | Need::SasePayload | Need::SaseBlockClose
        )
    });
    let prior_needs = if has_sase_need {
        std::mem::take(&mut item.needs)
    } else {
        Vec::new()
    };
    // Only a new task under a plain `@@route` keeps its drawer position,
    // now filed at the global route.
    item.drawer_bullet_target =
        match (item.drawer_bullet_target.take(), global.mode) {
            (
                Some(super::drawer_bullet::DrawerBulletTarget::NewTask {
                    text,
                    ..
                }),
                EditorMode::Task,
            ) => Some(super::drawer_bullet::DrawerBulletTarget::NewTask {
                route: global.route.clone(),
                text,
            }),
            _ => None,
        };
    item.mode = if has_sase_need {
        EditorMode::Incomplete
    } else {
        global.mode
    };
    item.route = global.route.clone();
    item.section = None;
    item.block_id = None;
    item.needs = global.needs.clone();
    if has_sase_need {
        for need in prior_needs {
            if !item.needs.contains(&need) {
                item.needs.push(need);
            }
        }
    }
    if item.dependencies.is_empty()
        && item.blocked_tasks.is_empty()
        && !had_task_dependency_need
        && !had_blocked_task_need
        && !had_target_need
    {
        return;
    }
    if had_task_dependency_need && !item.needs.contains(&Need::TaskDependency) {
        item.needs.push(Need::TaskDependency);
    }
    if had_blocked_task_need && !item.needs.contains(&Need::BlockedTask) {
        item.needs.push(Need::BlockedTask);
    }
    if let Some(target) = item.dependency_target.as_mut() {
        // A bare `@@route` routes a new dependent without naming a parent.
        if target.kind == DependencyTargetKind::NewTask
            && target.route.is_none()
        {
            target.route = global.route.clone();
            target.inherited = global.route.is_some();
        }
    } else if had_target_need {
        // Still ownerless: a bare route never names the dependent.
        if item.body.is_empty() {
            item.mode = EditorMode::Incomplete;
        }
        if !item.needs.contains(&Need::DependencyTarget) {
            item.needs.push(Need::DependencyTarget);
        }
    }
}

pub(super) struct EditorItemOutcome<'a> {
    pub(super) item: EditorItemParse,
    pub(super) declarations: Vec<GlobalDeclarationToken<'a>>,
}

/// Re-kind a resolved sub-bullet marker's spans to the task-toggle span
/// kinds, so the editor can color the marker distinctly the instant an item
/// becomes (or is one keystroke from becoming) a toggle.
pub(super) fn rekind_sub_bullet_spans(spans: &mut [Span]) {
    for span in spans {
        span.kind = match span.kind {
            SpanKind::SubBulletRoute => SpanKind::TaskToggleRoute,
            SpanKind::SubBulletBlockId => SpanKind::TaskToggleBlockId,
            other => other,
        };
    }
}

/// Build an `existing_task` dependency target when the item resolved an
/// explicit existing-task owner. `None` (no target) when the route or
/// block ID is still unknown.
fn existing_dependency_target(
    route: &Option<String>,
    block_id: &Option<String>,
) -> Option<DependencyTarget> {
    match (route, block_id) {
        (Some(route), Some(block_id)) => Some(DependencyTarget {
            kind: DependencyTargetKind::ExistingTask,
            route: Some(route.clone()),
            block_id: Some(block_id.clone()),
            inherited: false,
        }),
        _ => None,
    }
}

/// Anticipate the narrow colon alias while its `@route:` owner is still
/// being typed: a known route with no block ID yet, on a bare colon-link
/// marker, will resolve to an existing task once the ID lands.
fn pending_colon_dependency_target(
    route: &Option<String>,
    marker_text: Option<&str>,
) -> Option<DependencyTarget> {
    let marker = marker_text?;
    if !(marker.starts_with('@') || marker.starts_with('^'))
        || !marker.contains(':')
        || marker.contains('+')
        || marker.contains('#')
        || marker.contains('=')
        || marker.contains('!')
    {
        return None;
    }
    Some(DependencyTarget {
        kind: DependencyTargetKind::ExistingTask,
        route: route.clone(),
        block_id: None,
        inherited: false,
    })
}

fn dependency_owner_mode_word(mode: EditorMode) -> &'static str {
    match mode {
        EditorMode::Bullet => "section-bullet",
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            "project-note"
        }
        EditorMode::PomodoroNote => "Pomodoro-note",
        EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        | EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge => "Pomodoro session-operator",
        EditorMode::PomodoroClose => "Pomodoro-close",
        EditorMode::PomodoroPast => "Pomodoro-past",
        EditorMode::PomodoroStart => "Pomodoro-start",
        EditorMode::TaskComplete => "task-complete",
        EditorMode::RecordNote => "record-note",
        EditorMode::RecordUpdate => "record-update",
        EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate => "notebook note",
        EditorMode::Ref => "reference",
        EditorMode::PomodoroLink | EditorMode::PomodoroTask => {
            "Pomodoro-ledger-link"
        }
        EditorMode::TaskToggle
        | EditorMode::TaskTag
        | EditorMode::TaskSaseBlock
        | EditorMode::SubBullet
        | EditorMode::TaskDependency => "task-toggle",
        EditorMode::TaskMove | EditorMode::TaskMerge => "task transfer",
        EditorMode::Task | EditorMode::Incomplete | EditorMode::NotePull => {
            "task"
        }
        EditorMode::TaskGoto => "Go To",
    }
}

fn dependency_unsupported_target_diagnostic(
    mode: EditorMode,
    range: Option<(usize, usize)>,
    sigil: u8,
) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code: "dependency_unsupported_target",
        message: format!(
            "task relationships need a task owner: '{sigil}note:block-id' cannot \
             attach to a {} capture (add task text or '@note+task-id' for \
             the dependent)",
            dependency_owner_mode_word(mode),
            sigil = sigil as char,
        ),
        range,
        rewrite: None,
    }
}

fn invalid_dependency_target_diagnostic(
    marker_text: &str,
    range: Option<(usize, usize)>,
    sigil: u8,
) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code: "invalid_dependency_target",
        message: format!(
            "relationship-only '{marker_text}' must be bare: it mixes a \
             Pomodoro action with '{sigil}note:block-id' (capture them as \
             separate blank-line items)",
            sigil = sigil as char
        ),
        range,
        rewrite: None,
    }
}

/// Add the need of every relationship modifier that is still being typed.
fn push_relationship_needs(needs: &mut Vec<Need>, found: &ItemDependencySet) {
    for (open, need) in [
        (&found.partials, Need::TaskDependency),
        (&found.blocked_partials, Need::BlockedTask),
        (&found.relation_target_partials, Need::RelationTarget),
        (&found.relation_label_partials, Need::RelationLabel),
    ] {
        if !open.is_empty() && !needs.contains(&need) {
            needs.push(need);
        }
    }
}

/// One diagnostic per malformed relationship modifier: `&` and `*` first,
/// then `~` / `~~`. Colon/caret shorthand shapes (`&:id`, `&^note:id`
/// and the `*` / `~` analogues) are skipped here: the draft pre-pass
/// reports them once per draft with a rewrite when the `^id` exists.
fn invalid_relationship_diagnostics(
    found: &ItemDependencySet,
) -> Vec<Diagnostic> {
    let dependencies = found
        .invalid
        .iter()
        .chain(&found.blocked_invalid)
        .filter(|invalid| invalid.draft_rewrite.is_none())
        .map(|invalid| ("invalid_dependency", invalid));
    let relations = found
        .relation_invalid
        .iter()
        .filter(|invalid| invalid.draft_rewrite.is_none())
        .map(|invalid| ("invalid_relation", invalid));
    dependencies
        .chain(relations)
        .map(|(code, invalid)| Diagnostic {
            severity: Severity::Error,
            code,
            message: invalid.message.clone(),
            range: Some((invalid.start, invalid.end)),
            rewrite: None,
        })
        .collect()
}

/// Draft-local pre-pass over one parsed draft: standalone trailing `^id`
/// naming, the `DraftTargetTable` with every `local_ref_*` diagnostic and
/// the cycle check, draft-ref resolution, and colon/caret shorthand
/// rewrites. Runs after global inheritance so routes are final; item
/// diagnostics flow into the top-level parse like every other item
/// diagnostic.
fn attach_draft_ref_diagnostics(
    raw_items: &[CaptureItem<'_>],
    items: &mut [EditorItemParse],
    options: &EditorParseOptions<'_>,
) {
    attach_standalone_caret_ids(raw_items, items);
    let table =
        DraftTargetTable::build(map_draft_targets(raw_items, items, options));
    for diagnostic in table.duplicate_diagnostics() {
        push_draft_diagnostic(items, diagnostic);
    }
    let cycle = {
        let (slots, uses): (Vec<_>, Vec<_>) =
            editor_draft_uses(items).into_iter().unzip();
        let found = table.resolve_all(&uses);
        for refusal in &found.refusals {
            push_draft_diagnostic(items, refusal);
        }
        for (slot, resolved) in slots.into_iter().zip(found.resolved) {
            let Some(resolved) = resolved else {
                continue;
            };
            let resolution = Some(DraftResolution {
                item: resolved.target.item,
                sub_bullet: resolved.target.sub_bullet,
                text: resolved.text,
                span: resolved.span,
            });
            let item = &mut items[slot.item];
            match slot.kind {
                DraftRefKind::WaitsOn => {
                    item.dependencies[slot.entry].draft_resolution = resolution;
                }
                DraftRefKind::Blocks => {
                    item.blocked_tasks[slot.entry].draft_resolution =
                        resolution;
                }
                DraftRefKind::Relation(_) => {
                    item.relations[slot.entry].draft_resolution = resolution;
                }
            }
        }
        found.cycle
    };
    // Colon/caret shorthand shapes, skipped per-item above, with a
    // rewrite when the `^id` names a draft task.
    for (raw_item, item) in raw_items.iter().zip(items.iter_mut()) {
        let found = scan_item_dependencies(raw_item);
        let invalids = found
            .invalid
            .iter()
            .chain(found.blocked_invalid.iter())
            .map(|invalid| ("invalid_dependency", invalid))
            .chain(
                found
                    .relation_invalid
                    .iter()
                    .map(|invalid| ("invalid_relation", invalid)),
            );
        for (code, invalid) in invalids {
            let Some(hint) = invalid.draft_rewrite.as_ref() else {
                continue;
            };
            let block_id = match hint {
                super::dependencies::DraftRewriteHint::ColonId(id) => id,
                super::dependencies::DraftRewriteHint::CaretNoteId(id) => id,
            };
            let raw = invalid.raw.clone();
            let sigil = raw.chars().next().unwrap_or('&');
            let sigil_text: &str = if sigil == '~' && raw.starts_with("~~") {
                "~~"
            } else {
                raw.get(..1).unwrap_or("&")
            };
            let rewrite = super::draft_refs::colon_caret_rewrite(
                &table,
                sigil_text,
                block_id,
                (invalid.start, invalid.end),
            );
            item.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                message: invalid.message.clone(),
                range: Some((invalid.start, invalid.end)),
                rewrite,
            });
        }
    }
    if let Some(diagnostic) = cycle {
        push_draft_diagnostic(items, &diagnostic);
    }
}

/// Every task of a parsed draft, items and new projects' rows alike, as the
/// draft graph sees them. The pickers read their targets from here, so they
/// offer exactly the tasks a reference can name.
pub(crate) fn editor_draft_targets(
    raw_text: &str,
    items: &[EditorItemParse],
    options: &EditorParseOptions<'_>,
) -> Vec<DraftItemTarget> {
    let (draft, _) = split_editor_draft(raw_text, options);
    map_draft_targets(&draft.items, items, options)
}

fn map_draft_targets(
    raw_items: &[CaptureItem<'_>],
    items: &[EditorItemParse],
    options: &EditorParseOptions<'_>,
) -> Vec<DraftItemTarget> {
    items
        .iter()
        .enumerate()
        .map(|(position, item)| {
            editor_draft_target(
                position,
                item,
                raw_items.get(position),
                options,
            )
        })
        .collect()
}

/// Where one draft-local modifier sits: its item, its family, and its index
/// in that family's entry list.
#[derive(Debug, Clone, Copy)]
struct DraftRefSlot {
    item: usize,
    kind: DraftRefKind,
    entry: usize,
}

/// Every draft-local modifier that some task owns, grouped by owner: each
/// item's own first, then its rows' in order.
fn editor_draft_uses(
    items: &[EditorItemParse],
) -> Vec<(DraftRefSlot, DraftRefUse<'_>)> {
    let mut uses = Vec::new();
    for (index, item) in items.iter().enumerate() {
        for (kind, entries) in [
            (DraftRefKind::WaitsOn, &item.dependencies),
            (DraftRefKind::Blocks, &item.blocked_tasks),
        ] {
            uses.extend(entries.iter().enumerate().filter_map(
                |(entry, found)| {
                    let slot = DraftRefSlot {
                        item: index,
                        kind,
                        entry,
                    };
                    let used = DraftRefUse {
                        owner: found.owner.occurrence(index)?,
                        kind,
                        draft_ref: found.draft_ref.as_ref()?,
                        range: (found.start, found.end),
                    };
                    Some((slot, used))
                },
            ));
        }
        uses.extend(item.relations.iter().enumerate().filter_map(
            |(entry, found)| {
                let kind = DraftRefKind::Relation(found.direction);
                let slot = DraftRefSlot {
                    item: index,
                    kind,
                    entry,
                };
                let used = DraftRefUse {
                    owner: found.owner.occurrence(index)?,
                    kind,
                    draft_ref: found.draft_ref.as_ref()?,
                    range: (found.start, found.end),
                };
                Some((slot, used))
            },
        ));
    }
    uses.sort_by_key(|(_, found): &(DraftRefSlot, DraftRefUse<'_>)| {
        found.owner
    });
    uses
}

fn push_draft_diagnostic(
    items: &mut [EditorItemParse],
    diagnostic: &DraftDiagnostic,
) {
    if let Some(item) = items.get_mut(diagnostic.item) {
        item.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: diagnostic.code,
            message: diagnostic.message.clone(),
            range: Some(diagnostic.range),
            rewrite: diagnostic.rewrite.clone(),
        });
    }
}

/// One parsed editor item as the draft table sees it. Anchors only name
/// tasks this capture creates (`Task`, `PomodoroTask`, a new project's
/// rows); existing-task selections never anchor.
fn editor_draft_target(
    position: usize,
    item: &EditorItemParse,
    raw_item: Option<&CaptureItem<'_>>,
    options: &EditorParseOptions<'_>,
) -> DraftItemTarget {
    let can_be_target = matches!(
        item.mode,
        EditorMode::Task
            | EditorMode::TaskDependency
            | EditorMode::TaskToggle
            | EditorMode::SubBullet
            | EditorMode::PomodoroLink
            | EditorMode::PomodoroTask
            | EditorMode::ProjectNote
            | EditorMode::PomodoroProjectNote
    );
    let explicit_id = match item.mode {
        EditorMode::Task | EditorMode::PomodoroTask => item.block_id.clone(),
        _ => None,
    };
    let kind_word = if item.mode == EditorMode::Incomplete {
        "incomplete item".to_string()
    } else {
        dependency_owner_mode_word(item.mode).to_string()
    };
    let title = match (&item.mode, &item.route, &item.block_id) {
        (
            EditorMode::TaskDependency
            | EditorMode::TaskToggle
            | EditorMode::SubBullet
            | EditorMode::PomodoroLink,
            Some(route),
            Some(block_id),
        ) if item.targets.is_empty() => existing_task_title(route, block_id),
        _ => short_title(&item.body),
    };
    let mut project = editor_draft_project(item);
    let mut id_span = draft_id_span(item);
    let first_line = raw_item.and_then(|raw_item| raw_item.lines.first());
    // A list bullet reaches here past its marker and reads no route.
    let title_span = first_line
        .and_then(|line| {
            line_title_range(
                &line.raw,
                item.list.is_none(),
                &item.spans,
                options,
            )
        })
        .or(Some((item.start, item.end)));
    // A project's rows and moves carry block-ID spans of their own, and its
    // seal may sit on one of those lines: only the header describes `^prj`.
    if let Some(project) = project.as_mut() {
        locate_draft_rows(project, item, raw_item, options);
    }
    if project.is_some()
        && let Some(header) = first_line.map(|line| line.raw)
    {
        id_span = item
            .spans
            .iter()
            .rev()
            .find(|span| {
                matches!(
                    span.kind,
                    SpanKind::TaskBlockId | SpanKind::PomodoroBlockId
                ) && span.end <= header.end
            })
            .map(|span| (span.start, span.end));
    }
    DraftItemTarget {
        index: position,
        route: item.route.clone(),
        explicit_id,
        can_be_target,
        multi_target: !item.targets.is_empty(),
        project,
        title,
        kind_word,
        id_span,
        title_span,
        list_key: item
            .list
            .as_ref()
            .map(|list| (list.header_start, list.header_end)),
    }
}

/// The new project an editor item creates, with its rows. An unfinished ID
/// or move turns the item `Incomplete`, but the seal still names a project
/// and its other rows keep their references.
fn editor_draft_project(item: &EditorItemParse) -> Option<DraftProject> {
    let sealed = matches!(
        item.mode,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
    ) || (item.mode == EditorMode::Incomplete
        && super::completion::has_sealed_project_note_marker(item));
    let slug = item.block_id.as_deref().filter(|_| sealed)?;
    Some(DraftProject::new(
        item.route.as_deref(),
        slug,
        &item.sub_bullets,
    ))
}

/// Exact source ranges for one project's rows: each task ID token, and each
/// title without its markers.
fn locate_draft_rows(
    project: &mut DraftProject,
    item: &EditorItemParse,
    raw_item: Option<&CaptureItem<'_>>,
    options: &EditorParseOptions<'_>,
) {
    for row in &mut project.rows {
        let Some(source) = item.sub_bullets[row.sub_bullet].source.as_ref()
        else {
            continue;
        };
        row.id_span = row.explicit_id.as_ref().and_then(|_| {
            item.spans
                .iter()
                .find(|span| {
                    span.kind == SpanKind::ProjectTaskBlockId
                        && source.start <= span.start
                        && span.end <= source.end
                })
                .map(|span| (span.start, span.end))
        });
        row.title_span = raw_item
            .and_then(|raw_item| {
                raw_item
                    .lines
                    .iter()
                    .find(|line| line.raw.start == source.start)
            })
            .and_then(|line| match classify_authored_line(line.raw) {
                AuthoredLineClass::Item(authored) => line_title_range(
                    &RawLine {
                        text: authored.body,
                        start: authored.body_start,
                        end: line.raw.end,
                    },
                    false,
                    &item.spans,
                    options,
                ),
                _ => None,
            });
    }
}

/// The range of a task line's own text: what is left once its markers,
/// task ID, and leading checkbox are set aside, escapes included. `spans`
/// are the item's, which hold the `%` and `#` markers a single line's own
/// parse leaves in its body.
fn line_title_range(
    line: &RawLine<'_>,
    header: bool,
    spans: &[Span],
    options: &EditorParseOptions<'_>,
) -> Option<(usize, usize)> {
    let parsed = parse_editor_line_with(
        tokenize_line_with_spans(line),
        line.text,
        line.start,
        header,
        !header,
        &[],
        !header,
        options.priority_level_count,
        options.task_tag_catalog(),
    );
    let is_title = |token: &&Token<'_>| {
        !spans.iter().any(|span| {
            matches!(
                span.kind,
                SpanKind::TaskType
                    | SpanKind::Schedule
                    | SpanKind::Snooze
                    | SpanKind::Priority
                    | SpanKind::Fresh
                    | SpanKind::TaskTagSigil
                    | SpanKind::TaskTag
                    | SpanKind::Directive
                    | SpanKind::SaseBlockPayload
                    | SpanKind::SaseMachine
                    | SpanKind::TaskBlockId
            ) && span.start < token.end
                && token.start < span.end
        })
    };
    let start = parsed.body_tokens.iter().find(is_title)?.start;
    let end = parsed.body_tokens.iter().rev().find(is_title)?.end;
    let text = line.text.get(start - line.start..end - line.start)?;
    let (_, title) = split_leading_checkbox(text);
    (!title.is_empty()).then(|| (end - title.len(), end))
}

/// The explicit `^id` / `:id` token range for `resolved_span`: the last
/// block-ID span on the item, when one names the claimed ID.
fn draft_id_span(item: &EditorItemParse) -> Option<(usize, usize)> {
    item.spans
        .iter()
        .rev()
        .find(|span| {
            matches!(
                span.kind,
                SpanKind::TaskBlockId
                    | SpanKind::TaskToggleBlockId
                    | SpanKind::SubBulletBlockId
                    | SpanKind::ProjectTaskBlockId
                    | SpanKind::PomodoroBlockId
                    | SpanKind::ProjectTaskMoveBlockId
                    | SpanKind::NotebookBlockId
                    | SpanKind::ActiveTaskBlockId
            )
        })
        .map(|span| (span.start, span.end))
}

/// Report what each nested row's trailing `^` names. This runs last, so a
/// row that still needs its ID turns the item `Incomplete` without changing
/// how the item's route, references, and requirements were read.
fn settle_editor_row_ids(item: &mut EditorItemParse) {
    if item.sub_bullets.iter().all(|row| row.row_id.is_none()) {
        return;
    }
    let host =
        super::row_ids::editor_host(item, item.mode, item.section.as_deref());
    super::row_ids::settle_rows(
        super::row_ids::host_takes_row_ids(host),
        item.list.is_none(),
        &mut item.sub_bullets,
    );
    for row_id in item
        .sub_bullets
        .iter()
        .filter_map(|row| row.row_id.as_ref())
    {
        let (start, end) = row_id.range;
        let (start, kind) = match &row_id.id {
            None => {
                item.mode = EditorMode::Incomplete;
                if !item.needs.contains(&Need::BlockId) {
                    item.needs.push(Need::BlockId);
                }
                (start, SpanKind::InteractivePlaceholder)
            }
            Some(id) => {
                if let Some(message) = super::row_ids::reserved_row_id_error(id)
                {
                    item.diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_project_task_id",
                        message,
                        range: Some((start, end)),
                        rewrite: None,
                    });
                    continue;
                }
                (start + 1, SpanKind::ProjectTaskBlockId)
            }
        };
        item.spans.push(Span {
            start,
            end,
            kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    item.spans.sort_by_key(|span| (span.start, span.end));
}

/// Name a standalone blank-line task with a valid trailing `^id`,
/// keeping its route. A lone `^`, an invalid charset, and an escaped
/// `\^id` stay prose; a reserved `^prj` is diagnosed.
fn attach_standalone_caret_ids(
    raw_items: &[CaptureItem<'_>],
    items: &mut [EditorItemParse],
) {
    for (raw_item, item) in raw_items.iter().zip(items.iter_mut()) {
        if item.mode != EditorMode::Task
            || item.list.is_some()
            || !item.targets.is_empty()
            || item.has_local_destination
            || !item.local_destination_markers.is_empty()
        {
            continue;
        }
        let Some(named) = super::draft_refs::standalone_caret_id(&item.body)
        else {
            continue;
        };
        let block_id = match &named {
            super::draft_refs::StandaloneCaretId::Named {
                block_id, ..
            } => block_id.as_str(),
            super::draft_refs::StandaloneCaretId::Reserved => "prj",
        };
        let id_range = raw_item.lines.first().and_then(|line| {
            standalone_caret_range(&line.raw, block_id, &item.spans)
        });
        match named {
            super::draft_refs::StandaloneCaretId::Reserved => {
                item.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_project_task_id",
                    message: reserved_project_task_id_error("prj"),
                    range: id_range,
                    rewrite: None,
                });
            }
            super::draft_refs::StandaloneCaretId::Named { body, block_id } => {
                item.body = body;
                if let Some(target) = item.dependency_target.as_mut() {
                    target.block_id = Some(block_id.clone());
                }
                item.block_id = Some(block_id);
                if let Some((start, end)) = id_range {
                    item.spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::TaskBlockId,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
        }
    }
}

/// Where a standalone task's `^id` stands on its line: the last such token
/// outside every marker, so a `^id` inside a label or a `%sase:` payload is
/// never taken for it.
fn standalone_caret_range(
    line: &RawLine<'_>,
    block_id: &str,
    spans: &[Span],
) -> Option<(usize, usize)> {
    tokenize_line_with_spans(line)
        .iter()
        .rev()
        .filter(|token| {
            token
                .text
                .strip_prefix('^')
                .is_some_and(|id| id.eq_ignore_ascii_case(block_id))
        })
        .find(|token| {
            !spans
                .iter()
                .any(|span| span.start < token.end && token.start < span.end)
        })
        .map(|token| (token.start, token.end))
}

/// Attach a dependency rejection to an operator item (Pomodoro close,
/// start, adjustment, or shift) that claimed the draft before the generic
/// marker pass could: the modifiers are listed, malformed ones diagnosed,
/// and the combination refused with a targeted diagnostic.
pub(super) fn attach_operator_dependency_rejection<'a>(
    mut outcome: EditorItemOutcome<'a>,
    item: &CaptureItem<'a>,
) -> EditorItemOutcome<'a> {
    let found = scan_item_dependencies(item);
    if found.is_empty() {
        return outcome;
    }
    outcome.item.dependencies = found.dependency_entries();
    outcome.item.blocked_tasks = found.blocked_task_entries();
    outcome.item.relations = found.relation_entries();
    outcome
        .item
        .diagnostics
        .extend(invalid_relationship_diagnostics(&found));
    outcome
        .item
        .diagnostics
        .push(dependency_unsupported_target_diagnostic(
            outcome.item.mode,
            None,
            found.sigil(),
        ));
    push_relationship_needs(&mut outcome.item.needs, &found);
    outcome
}

/// A `:` task-link picker query: a single-line, single-token item starting
/// with `:`. It is never executable, so the editor reports `incomplete`
/// needing `task_link` with one `interactive_placeholder` span over the
/// whole token (sigil included) and no diagnostics. A `@@` declaration
/// never applies to it, exactly like the `^` picker family.
pub(super) fn parse_editor_task_link_item<'a>(
    item: &CaptureItem<'a>,
) -> Option<EditorItemOutcome<'a>> {
    let token = task_link_query_token(item)?;
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: String::new(),
            mode: EditorMode::Incomplete,
            route: None,
            section: None,
            block_id: None,
            needs: vec![Need::TaskLink],
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans: vec![Span {
                start: token.start,
                end: token.end,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            }],
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

/// A whole-draft `@route^id` caret Go To: a single-line, single-token
/// item holding the whole draft reports mode `task_goto` with empty
/// `needs`, the route and block ID, `task_block_id_route` / `task_block_id`
/// spans (the caret itself unspanned), and no diagnostics. A `@@`
/// declaration never applies to it.
pub(super) fn parse_editor_caret_goto_item<'a>(
    item: &CaptureItem<'a>,
) -> Option<EditorItemOutcome<'a>> {
    let claimed = caret_goto_token(item)?;
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: String::new(),
            mode: EditorMode::TaskGoto,
            route: Some(claimed.route.to_ascii_lowercase()),
            section: None,
            block_id: Some(claimed.block_id.to_string()),
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans: vec![
                Span {
                    start: claimed.route_range.0,
                    end: claimed.route_range.1,
                    kind: SpanKind::TaskBlockIdRoute,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                },
                Span {
                    start: claimed.id_range.0,
                    end: claimed.id_range.1,
                    kind: SpanKind::TaskBlockId,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                },
            ],
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

/// A whole-item `!` token: a still-typing query reports `incomplete`
/// needing `task_complete` with one `interactive_placeholder` span over
/// the whole token (sigil included); a complete token reports
/// `task_complete` with sigil/note/block-ID spans and the per-item
/// `task_complete` object; a claimed invalid token reports `task_complete`
/// with an `invalid_task_complete` diagnostic, mirroring how a padded
/// `^route:id` keeps `pomodoro_link` with its diagnostic. A `@@`
/// declaration never applies to it, exactly like the `:` picker family.
pub(super) fn parse_editor_task_complete_item<'a>(
    item: &CaptureItem<'a>,
) -> Option<EditorItemOutcome<'a>> {
    let claim = claim_bang_item(item)?;
    match claim {
        BangClaim::Query { raw: _, start, end } => Some(whole_item_bang(
            item,
            EditorMode::Incomplete,
            vec![Need::TaskComplete],
            None,
            None,
            vec![Span {
                start,
                end,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            }],
            Vec::new(),
        )),
        BangClaim::Complete(dependency) => {
            Some(bang_item_outcome(item, &dependency, Vec::new(), Vec::new()))
        }
        BangClaim::Invalid(invalid) => Some(whole_item_bang(
            item,
            EditorMode::TaskComplete,
            Vec::new(),
            None,
            None,
            Vec::new(),
            vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_task_complete",
                message: invalid.message.clone(),
                range: Some((invalid.start, invalid.end)),
                rewrite: None,
            }],
        )),
    }
}

/// The editor view of a complete `!note:block-id`: its spans and object, plus
/// what an answer's bullets add.
fn bang_item_outcome<'a>(
    item: &CaptureItem<'a>,
    dependency: &super::dependencies::DependencyRef,
    answer_spans: Vec<Span>,
    diagnostics: Vec<Diagnostic>,
) -> EditorItemOutcome<'a> {
    let entry = TaskCompleteEntry {
        raw: dependency.raw.clone(),
        note: dependency.note.clone(),
        block_id: dependency.block_id.clone(),
        quoted: dependency.quoted,
        start: dependency.start,
        end: dependency.end,
    };
    let span = |start, end, kind| Span {
        start,
        end,
        kind,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    };
    let mut spans = vec![
        span(
            dependency.start,
            dependency.start + 1,
            SpanKind::TaskCompleteSigil,
        ),
        span(
            dependency.start + 1,
            dependency.block_start - 1,
            SpanKind::TaskCompleteNote,
        ),
        span(
            dependency.block_start,
            dependency.block_end,
            SpanKind::TaskCompleteBlockId,
        ),
    ];
    spans.extend(answer_spans);
    whole_item_bang(
        item,
        EditorMode::TaskComplete,
        Vec::new(),
        Some(dependency.block_id.clone()),
        Some(entry),
        spans,
        diagnostics,
    )
}

/// The editor view of a question item with answer bullets, or `None` for
/// every other item. The field spans are the ones record bullets get.
fn parse_editor_question_answer<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
) -> Option<EditorItemOutcome<'a>> {
    let claim = super::question_answer::claim(item, options.question_policy)?;
    let spans = claim
        .answer
        .fields()
        .into_iter()
        .flat_map(|field| {
            [
                (field.key_range, SpanKind::RecordFieldKey),
                (field.value_range, SpanKind::RecordFieldValue),
            ]
            .map(|((start, end), kind)| Span {
                start,
                end,
                kind,
                project_note: None,
                title: None,
                key: Some(field.key.clone()),
                section_action: None,
            })
        })
        .collect();
    let diagnostics = claim
        .problems
        .into_iter()
        .map(|problem| Diagnostic {
            severity: Severity::Error,
            code: super::question_answer::INVALID_QUESTION_ANSWER,
            message: problem.message,
            range: Some(problem.range),
            rewrite: None,
        })
        .collect();
    Some(bang_item_outcome(
        item,
        &claim.dependency,
        spans,
        diagnostics,
    ))
}

/// One write files one record, so the second answered question is refused.
fn attach_second_answer_diagnostic(outcomes: &mut [EditorItemOutcome<'_>]) {
    // Only an answer leaves a complete `!note:block-id` with lines below it.
    let mut answered = outcomes.iter_mut().filter_map(|outcome| {
        let item = &mut outcome.item;
        let task = item.task_complete.as_ref()?;
        let range = (task.start, task.end);
        (item.line_end > item.line_start).then_some((item, range))
    });
    let (Some((first, _)), Some((second, range))) =
        (answered.next(), answered.next())
    else {
        return;
    };
    second.diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: super::question_answer::INVALID_QUESTION_ANSWER,
        message: super::question_answer::second_answer_error(first.line_start),
        range: Some(range),
        rewrite: None,
    });
}

fn whole_item_bang<'a>(
    item: &CaptureItem<'a>,
    mode: EditorMode,
    needs: Vec<Need>,
    block_id: Option<String>,
    task_complete: Option<TaskCompleteEntry>,
    spans: Vec<Span>,
    diagnostics: Vec<Diagnostic>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: String::new(),
            mode,
            route: None,
            section: None,
            block_id,
            needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete,
            list: None,
            spans,
            diagnostics,
            sub_bullets: Vec::new(),
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// A terminal-plus task selector is unresolved editor input. Like the
/// leading-colon picker, it is never previewed or submitted as an ordinary
/// task; the explicit selection writes a scoped `@route+block-id` marker.
/// The exact lone parent-line `+` remains the existing Pomodoro adjustment.
/// Beside `&`/`*` the outcome keeps those modifiers and does not diagnose
/// them as an unsupported operator target.
pub(super) fn parse_editor_parent_task_item<'a>(
    item: &CaptureItem<'a>,
) -> Option<EditorItemOutcome<'a>> {
    let selector = parent_task_selector_tokens(item)
        .into_iter()
        .find(|selector| !selector.dual_use_adjustment)?;
    let token = selector.token;
    let found = scan_item_dependencies(item);
    let mut needs = vec![Need::TaskParent];
    push_relationship_needs(&mut needs, &found);
    let diagnostics = invalid_relationship_diagnostics(&found);
    let parent = item.lines.first()?;
    let parent_tokens = tokenize_line_with_spans(&parent.raw);
    let (_, parent_deps) = extract_line_dependencies(
        parent_tokens,
        parent.raw.text,
        parent.raw.start,
        true,
    );
    let mut spans = parent_deps.spans;
    spans.push(Span {
        start: token.start,
        end: token.end,
        kind: SpanKind::InteractivePlaceholder,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    });
    spans.sort_by_key(|span| (span.start, span.end));
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: String::new(),
            mode: EditorMode::Incomplete,
            route: None,
            section: None,
            block_id: None,
            needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: found.dependency_entries(),
            blocked_tasks: found.blocked_task_entries(),
            relations: found.relation_entries(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics,
            sub_bullets: Vec::new(),
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

#[allow(clippy::too_many_lines)]
/// A whole-item bare URL admitted by the routing policy: mode `ref`
/// with one `ref_url` span over the URL token, `<>` included, plus an
/// ordinary `route` span when exactly one plain `@route` token leads or
/// trails it. When `listen` is true (the `%l` directive was typed) the
/// claim produces a listen reference; otherwise a plain reference.
/// Anything else (extra text, child lines, markers, `@@`) falls through
/// to the generic path, exactly like execution. A bare URL remains
/// submittable and never acquires a required `needs` entry merely because
/// a client can offer a parent picker.
fn parse_editor_ref_item<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    listen: bool,
) -> Option<EditorItemOutcome<'a>> {
    let policy = options.url_routing?;
    if item.lines.len() != 1 {
        return None;
    }
    if !scan_item_dependencies(item).is_empty() {
        return None;
    }
    let parent = item.lines.first()?.raw;
    let tokens = tokenize_line_with_spans(&parent);
    if tokens.iter().any(|token| token.text.starts_with("@@")) {
        return None;
    }
    if tokens.len() == 1 {
        let token = tokens[0];
        let intent = classify_token(token.text)?;
        if !policy.admits(&intent, RoutingEntry::Capture) {
            return None;
        }
        return Some(EditorItemOutcome {
            item: EditorItemParse {
                index: item.index,
                start: item.start,
                end: item.end,
                line_start: item.line_start,
                line_end: item.line_end,
                body: token.text.to_string(),
                mode: EditorMode::Ref,
                route: None,
                section: None,
                block_id: None,
                needs: Vec::new(),
                ref_listen: listen,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: None,
                pomodoro_merge: None,
                pomodoro_close: None,
                pomodoro_past: None,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                task_complete: None,
                list: None,
                spans: vec![Span {
                    start: token.start,
                    end: token.end,
                    kind: SpanKind::RefUrl,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                }],
                diagnostics: Vec::new(),
                sub_bullets: Vec::new(),
                has_local_destination: false,
                local_destination_markers: Vec::new(),
                drawer_bullet_target: None,
                targets: Vec::new(),
                merge_in: None,
                req_markers: Vec::new(),
                has_clip: false,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                copied_lines: Vec::new(),
            },
            declarations: Vec::new(),
        });
    }
    if tokens.len() == 2 {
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
        let route = super::item::plain_ref_route(route_token.text)?;
        return Some(EditorItemOutcome {
            item: EditorItemParse {
                index: item.index,
                start: item.start,
                end: item.end,
                line_start: item.line_start,
                line_end: item.line_end,
                body: url_token.text.to_string(),
                mode: EditorMode::Ref,
                route: Some(route.clone()),
                section: None,
                block_id: None,
                needs: Vec::new(),
                ref_listen: listen,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: None,
                pomodoro_merge: None,
                pomodoro_close: None,
                pomodoro_past: None,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                task_complete: None,
                list: None,
                spans: vec![
                    Span {
                        start: url_token.start,
                        end: url_token.end,
                        kind: SpanKind::RefUrl,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    },
                    Span {
                        start: route_token.start,
                        end: route_token.end,
                        kind: SpanKind::Route,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    },
                ],
                diagnostics: Vec::new(),
                sub_bullets: Vec::new(),
                has_local_destination: true,
                local_destination_markers: vec![LocalDestinationMarker {
                    start: route_token.start,
                    end: route_token.end,
                    text: route_token.text.to_string(),
                    mode: EditorMode::Ref,
                    route: Some(route),
                    block_id: None,
                    section: None,
                }],
                drawer_bullet_target: None,
                targets: Vec::new(),
                merge_in: None,
                req_markers: Vec::new(),
                has_clip: false,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                copied_lines: Vec::new(),
            },
            declarations: Vec::new(),
        });
    }
    None
}

pub(super) fn parse_editor_item<'a>(
    item: &CaptureItem<'a>,
) -> EditorItemOutcome<'a> {
    parse_editor_item_top(item, &EditorParseOptions::routing_off())
}

/// Build the editor outcome for a claimed record item with the claim's
/// mode, needs, spans, and diagnostics.
/// Notes stay out of `sub_bullets` so task-only editor tooling
/// ignores them, exactly like the strict path.
fn record_editor_outcome<'a>(
    item: &CaptureItem<'a>,
    view: super::record::RecordEditorView,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: view.body,
            mode: view.mode,
            route: view.route,
            section: None,
            block_id: None,
            needs: view.needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: item.list.clone(),
            spans: view.spans,
            diagnostics: view.diagnostics,
            sub_bullets: view.clip_sites,
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

fn push_notebook_clip_directive_spans(
    spans: &mut Vec<Span>,
    item: &CaptureItem<'_>,
) {
    for occurrence in super::directive::collect_item(item) {
        if occurrence.clip_request().is_none() {
            continue;
        }
        let span = occurrence.span();
        if spans.iter().any(|existing| {
            existing.kind == SpanKind::Directive
                && existing.start == span.start
                && existing.end == span.end
        }) {
            continue;
        }
        spans.push(Span {
            start: span.start,
            end: span.end,
            kind: SpanKind::Directive,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
}

fn notebook_editor_outcome<'a>(
    item: &CaptureItem<'a>,
    mut view: super::notebook::NotebookEditorView,
) -> EditorItemOutcome<'a> {
    push_notebook_clip_directive_spans(&mut view.spans, item);
    view.spans.sort_by_key(|span| (span.start, span.end));
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: view.body,
            mode: view.mode,
            route: Some(view.route),
            section: view.section,
            block_id: view.block_id,
            needs: view.needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: item.list.clone(),
            spans: view.spans,
            diagnostics: view.diagnostics,
            sub_bullets: view.sub_bullets,
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

fn parse_editor_item_top<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
) -> EditorItemOutcome<'a> {
    let mut outcome = parse_editor_item_top_inner(item, options);
    if let Some(scopes) = options.route_scopes {
        for scope in super::draft::route_scope_tokens_for_item_with_sase(
            item,
            scopes,
            options.sase_blocks,
        ) {
            let parsed = &mut outcome.item;
            parsed.spans.retain(|span| {
                !(span.start == scope.start && span.end == scope.end)
            });
            parsed.spans.push(Span {
                start: scope.start,
                end: scope.end,
                kind: SpanKind::RouteScope,
                project_note: None,
                title: Some(scope.kind.as_str().to_string()),
                key: Some(scope.key.to_string()),
                section_action: None,
            });
            parsed.spans.sort_by_key(|span| (span.start, span.end));
            parsed.route = None;
            parsed.section = None;
            parsed.block_id = None;
            parsed.list = None;
            parsed.mode = EditorMode::Incomplete;
            parsed.has_local_destination = false;
            parsed.local_destination_markers.clear();
            if !parsed.needs.contains(&Need::Route) {
                parsed.needs.insert(0, Need::Route);
            }
        }
    }
    outcome
}

pub(super) fn parse_editor_item_top_inner<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
) -> EditorItemOutcome<'a> {
    if options.sase_blocks {
        let sase_pre = super::sase_block::pre_scan_and_mask_item_tails(item);
        let view =
            super::sase_block::masked_item_view(item, &sase_pre.masked_source);
        let sase_has_tail_or_fence = !sase_pre.tails.is_empty()
            || !item.sase_fences.is_empty()
            || !item.sase_recipe_lines.is_empty();
        let mut outcome = if view.lines.is_empty() {
            EditorItemOutcome {
                item: EditorItemParse {
                    index: item.index,
                    start: item.start,
                    end: item.end,
                    line_start: item.line_start,
                    line_end: item.line_end,
                    body: String::new(),
                    mode: EditorMode::Incomplete,
                    route: None,
                    section: None,
                    block_id: None,
                    needs: Vec::new(),
                    ref_listen: false,
                    pomodoro_start: None,
                    pomodoro_adjust: None,
                    pomodoro_shift: None,
                    pomodoro_split: None,
                    pomodoro_merge: None,
                    pomodoro_close: None,
                    pomodoro_past: None,
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    task_complete: None,
                    list: item.list.clone(),
                    spans: Vec::new(),
                    diagnostics: Vec::new(),
                    sub_bullets: Vec::new(),
                    has_local_destination: false,
                    local_destination_markers: Vec::new(),
                    drawer_bullet_target: None,
                    targets: Vec::new(),
                    merge_in: None,
                    req_markers: Vec::new(),
                    has_clip: false,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    copied_lines: Vec::new(),
                },
                declarations: Vec::new(),
            }
        } else {
            let parsed = parse_editor_item_top_core(
                &view,
                options,
                sase_has_tail_or_fence,
            );
            EditorItemOutcome {
                item: parsed.item,
                declarations: remap_type_marker_declarations(
                    parsed.declarations,
                    item.source,
                ),
            }
        };
        let type_occurrences = super::type_marker::collect_item(&view);
        let type_masked_src =
            super::type_marker::masked_source(&view, &type_occurrences);
        let type_masked_view =
            super::sase_block::masked_item_view(&view, &type_masked_src);
        let directives =
            super::directive::collect_item_with_sase(&type_masked_view, true);
        let sase_scan = super::sase_block::collect_sase_item(
            item,
            &sase_pre,
            &directives,
            options.agents,
        );
        let tag_names = outcome
            .item
            .spans
            .iter()
            .filter(|span| span.kind == SpanKind::TaskTag)
            .filter_map(|span| item.source.get(span.start..span.end))
            .collect::<Vec<_>>();
        super::sase_block::finalize_editor_sase_block(
            &mut outcome.item,
            item,
            &sase_scan,
            true,
            &tag_names,
        );
        attach_refused_task_tag(&mut outcome.item, item.source);
        return outcome;
    }
    let mut outcome = parse_editor_item_top_core(item, options, false);
    attach_refused_task_tag(&mut outcome.item, item.source);
    outcome
}

/// Report a typed `%o:<tag>` that `bob capture` refuses because this
/// existing-task item does something a tag never shares an item with. The
/// notes form and a marker-only tag edit pass; an item that is still
/// missing something, or already holds an error, says nothing more.
fn attach_refused_task_tag(parsed: &mut EditorItemParse, source: &str) {
    if parsed.route.is_none()
        || parsed.block_id.is_none()
        || !parsed.needs.is_empty()
        || !matches!(
            parsed.mode,
            EditorMode::SubBullet
                | EditorMode::TaskTag
                | EditorMode::TaskToggle
                | EditorMode::TaskDependency
                | EditorMode::PomodoroLink
        )
        || parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return;
    }
    let Some((start, end)) = parsed
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::TaskTag)
        .map(|span| (span.start, span.end))
    else {
        return;
    };
    let name = source.get(start..end).unwrap_or_default();
    let Some(message) = super::super::task_tag_policy::existing_task_refusal(
        parsed,
        &format!("%o:{name}"),
    ) else {
        return;
    };
    parsed.diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: super::directive::TASK_TAG_NOT_APPLICABLE_CODE,
        message,
        range: Some((start, end)),
        rewrite: None,
    });
}

/// Refuse each marker that adds to an idea note, as capture does, and offer
/// the owner's route instead. An address of a task that is already in the
/// note is fine.
fn attach_idea_note_diagnostics(
    raw_text: &str,
    outcomes: &mut [EditorItemOutcome<'_>],
    global: Option<&EditorGlobalDestination>,
    global_diagnostics: &mut Vec<Diagnostic>,
    policy: Option<&NotebookRoutePolicy>,
) {
    let Some(policy) = policy else {
        return;
    };
    if let Some(global) = global
        && let Some(route) = &global.route
    {
        global_diagnostics.extend(idea_note_diagnostic(
            raw_text,
            (global.start, global.end),
            route,
            policy,
        ));
    }
    // Every item of a list has the same header.
    let mut headers = HashSet::new();
    for outcome in outcomes {
        let item = &mut outcome.item;
        // A refused `>` line has its message already.
        for diagnostic in &mut item.diagnostics {
            if diagnostic.code == HOLDS_NO_CAPTURES_CODE
                && let Some(range) = diagnostic.range
                && let Some(route) =
                    raw_text.get(range.0..range.1).and_then(marker_route)
            {
                diagnostic.rewrite =
                    idea_note_diagnostic(raw_text, range, route, policy)
                        .and_then(|found| found.rewrite);
            }
        }
        let adds = matches!(
            item.mode,
            EditorMode::Task
                | EditorMode::Bullet
                | EditorMode::PomodoroTask
                | EditorMode::ProjectNote
                | EditorMode::PomodoroProjectNote
                | EditorMode::Ref
                | EditorMode::NotePull
                | EditorMode::NotebookCreate
        );
        let Some(route) = item.route.as_deref().filter(|_| adds) else {
            continue;
        };
        if policy.idea_note(route).is_none() {
            continue;
        }
        let header = item
            .list
            .as_ref()
            .map(|list| (list.header_start, list.header_end));
        if let Some(header) = header
            && !headers.insert(header)
        {
            continue;
        }
        let found = item
            .spans
            .iter()
            .map(|span| (span.start, span.end))
            .chain(header)
            .find_map(|range| {
                idea_note_diagnostic(raw_text, range, route, policy)
            });
        item.diagnostics.extend(found);
    }
}

/// The diagnostic for a marker at `range`, when it is spelled with `route`
/// and that is an idea note.
fn idea_note_diagnostic(
    raw_text: &str,
    range: (usize, usize),
    route: &str,
    policy: &NotebookRoutePolicy,
) -> Option<Diagnostic> {
    let marker = raw_text.get(range.0..range.1)?;
    if !marker_route(marker)?.eq_ignore_ascii_case(route) {
        return None;
    }
    let refusal = policy.idea_note(route)?;
    let sigils =
        &marker[..marker.len() - marker.trim_start_matches(['@', '^']).len()];
    let end = range.0 + sigils.len() + route.len();
    Some(Diagnostic {
        severity: Severity::Error,
        code: refusal.code(),
        message: refusal.to_string(),
        range: Some((range.0, end)),
        rewrite: refusal.owner.as_ref().map(|owner| DiagnosticRewrite {
            start: range.0,
            end,
            replacement: format!("{sigils}{owner}"),
            label: format!("Use @{owner}"),
        }),
    })
}

/// The route a marker such as `@route#section` starts with.
fn marker_route(marker: &str) -> Option<&str> {
    let rest = marker.trim_start_matches(['@', '^']);
    if rest.len() == marker.len() {
        return None;
    }
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

fn parse_editor_item_top_core<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    if let Some(caret_goto) = parse_editor_caret_goto_item(item) {
        return caret_goto;
    }
    // A `>` line is a transfer whatever its destination, so it claims before
    // notebooks and records. Record prose that holds a `>` is safe: the scan
    // claims a line only when a task source is all that comes before the `>`.
    let scan = super::transfer_destination::scan_transfer_item(
        item,
        options.record_policy,
        options.notebook_policy,
    );
    let escape = match scan {
        super::transfer::TransferScan::Unclaimed => None,
        super::transfer::TransferScan::Escaped { backslash_span, .. } => {
            Some(backslash_span)
        }
        claimed => {
            return parse_editor_claimed_transfer(item, options, claimed);
        }
    };
    if let Some(view) = super::notebook::editor_view_for_item(item, options) {
        return notebook_editor_outcome(item, view);
    }
    if let Some(view) = super::record::claim_editor_record(item, options) {
        return record_editor_outcome(item, view);
    }
    // The bullets of an answer are plain text, so they come before every
    // sigil too.
    if let Some(answer) = parse_editor_question_answer(item, options) {
        return answer;
    }
    if let Some(backslash) = escape {
        let mut escaped = item.source.to_string();
        escaped.replace_range(backslash.0..backslash.1, " ");
        let view = editor_item_view(item, &escaped);
        let outcome = parse_editor_item_without_transfer(
            &view,
            options,
            sase_has_tail_or_fence,
        );
        return EditorItemOutcome {
            item: outcome.item,
            declarations: remap_type_marker_declarations(
                outcome.declarations,
                item.source,
            ),
        };
    }
    if let Some(outcome) =
        parse_editor_merge_claim(item, options, sase_has_tail_or_fence)
    {
        return outcome;
    }
    parse_editor_item_without_transfer(item, options, sase_has_tail_or_fence)
}

/// Editor outcome for a claimed transfer. A notebook holds no tasks, so it
/// cannot name a source, and a notebook this draft creates later cannot be
/// the destination yet.
fn parse_editor_claimed_transfer<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    scan: super::transfer::TransferScan,
) -> EditorItemOutcome<'a> {
    if item.list.is_none()
        && let Some(error) = super::transfer_destination::notebook_conflict(
            &scan,
            options.notebook_policy,
            item.start,
        )
    {
        return notebook_editor_outcome(item, error.into_editor_view());
    }
    parse_editor_transfer_item(item, scan)
}

fn masked_editor_source(source: &str, from: usize, to: usize) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let end = to.min(bytes.len());
    let start = from.min(end);
    for byte in bytes.iter_mut().skip(start).take(end - start) {
        *byte = b' ';
    }
    String::from_utf8(bytes).unwrap_or_else(|_| source.to_string())
}

fn editor_item_view<'a>(
    item: &CaptureItem<'a>,
    source: &'a str,
) -> CaptureItem<'a> {
    let lines = item
        .lines
        .iter()
        .map(|line| ItemLine {
            raw: RawLine {
                text: source.get(line.raw.start..line.raw.end).unwrap_or(""),
                start: line.raw.start,
                end: line.raw.end,
            },
            line_number: line.line_number,
        })
        .collect();
    CaptureItem {
        source,
        index: item.index,
        start: item.start,
        end: item.end,
        line_start: item.line_start,
        line_end: item.line_end,
        lines,
        list: item.list.clone(),
        sase_fences: item.sase_fences.clone(),
        sase_recipe_lines: item.sase_recipe_lines.clone(),
    }
}

fn parse_editor_merge_claim<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> Option<EditorItemOutcome<'a>> {
    let parent = item.lines.first()?.raw;
    let scan = super::merge_in::scan_merge_in_line(
        &parent,
        item.source,
        item.lines.len() > 1,
    );
    match scan {
        super::merge_in::MergeInScan::Unclaimed => None,
        super::merge_in::MergeInScan::Escaped {
            backslash_span,
            arrow_span,
        } => {
            let mut masked_bytes = item.source.as_bytes().to_vec();
            let from = backslash_span.0.min(masked_bytes.len());
            for byte in masked_bytes.iter_mut().skip(from) {
                *byte = b' ';
            }
            let masked_text = String::from_utf8(masked_bytes)
                .unwrap_or_else(|_| item.source.to_string());
            let view = editor_item_view(item, &masked_text);
            let outcome = parse_editor_item_without_transfer(
                &view,
                options,
                sase_has_tail_or_fence,
            );
            // Restore literal tail (`< ...` without backslash) into body.
            let tail_literal = item
                .source
                .get(arrow_span.0..parent.end)
                .unwrap_or("")
                .trim_start()
                .to_string();
            let mut item_parse = outcome.item;
            if !tail_literal.is_empty() {
                if item_parse.body.trim().is_empty() {
                    item_parse.body = tail_literal.clone();
                } else {
                    item_parse.body = format!(
                        "{} {}",
                        item_parse.body.trim_end(),
                        tail_literal
                    );
                }
                if holds_marker_word(&tail_literal) {
                    keep_literal_tail(
                        &mut item_parse,
                        parent.end,
                        &tail_literal,
                    );
                }
            }
            item_parse.merge_in = None;
            Some(EditorItemOutcome {
                item: item_parse,
                declarations: remap_type_marker_declarations(
                    outcome.declarations,
                    item.source,
                ),
            })
        }
        super::merge_in::MergeInScan::Incomplete {
            sources,
            arrow,
            span,
            partial,
            ..
        } => {
            let (mut item_parse, remapped_declarations) = {
                let masked =
                    masked_editor_source(item.source, arrow.start, parent.end);
                let view = editor_item_view(item, &masked);
                let outcome = parse_editor_item_without_transfer(
                    &view,
                    options,
                    sase_has_tail_or_fence,
                );
                let remapped = remap_type_marker_declarations(
                    outcome.declarations,
                    item.source,
                );
                (outcome.item, remapped)
            };
            // Keep complete sources, add pending need + placeholder.
            let mut spans = item_parse.spans.clone();
            spans.push(Span {
                start: arrow.start,
                end: arrow.end,
                kind: SpanKind::MergeInArrow,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            for source in &sources {
                spans.push(Span {
                    start: source.start,
                    end: source.end,
                    kind: SpanKind::MergeInSource,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((partial_start, partial_end)) = partial {
                spans.push(Span {
                    start: partial_start,
                    end: partial_end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            } else {
                spans.push(Span {
                    start: arrow.end,
                    end: arrow.end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            spans.sort_by_key(|span| (span.start, span.end));
            item_parse.spans = spans;
            if !item_parse.needs.contains(&Need::MergeInSource) {
                item_parse.needs.push(Need::MergeInSource);
            }
            let _ = span;
            let merge_in = EditorMergeIn {
                arrow: EditorMergeInArrow {
                    start: arrow.start,
                    end: arrow.end,
                },
                sources: sources
                    .into_iter()
                    .map(|source| EditorMergeInSource {
                        start: source.start,
                        end: source.end,
                        marker: source.marker,
                        route: source.route,
                        block_id: source.block_id,
                    })
                    .collect(),
            };
            item_parse.merge_in = Some(merge_in);
            Some(EditorItemOutcome {
                item: item_parse,
                declarations: remapped_declarations,
            })
        }
        super::merge_in::MergeInScan::Invalid {
            code,
            message,
            span,
            rewrite,
        } => {
            let diagnostic = Diagnostic {
                severity: Severity::Error,
                code,
                message,
                range: Some(span),
                rewrite: rewrite.map(|rewrite| DiagnosticRewrite {
                    start: rewrite.start,
                    end: rewrite.end,
                    replacement: rewrite.replacement,
                    label: rewrite.label,
                }),
            };
            let mut item_parse = empty_editor_item(
                item,
                EditorMode::Incomplete,
                None,
                None,
                None,
                Vec::new(),
                vec![Span {
                    start: span.0,
                    end: span.1,
                    kind: SpanKind::MergeInArrow,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                }],
                vec![diagnostic],
            );
            item_parse.merge_in = None;
            Some(EditorItemOutcome {
                item: item_parse,
                declarations: Vec::new(),
            })
        }
        super::merge_in::MergeInScan::Valid { sources, arrow } => {
            Some(parse_editor_merge_valid(
                item,
                options,
                parent,
                sources,
                arrow,
                sase_has_tail_or_fence,
            ))
        }
    }
}

fn parse_editor_merge_valid<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    parent: RawLine<'_>,
    sources: Vec<super::merge_in::MergeInSource>,
    arrow: super::merge_in::MergeInArrow,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    if let Some(error) = super::notebook::first_notebook_task_route(
        options.notebook_policy,
        sources.iter().map(|source| {
            (source.route.as_str(), Some((source.start, source.end)))
        }),
        item.start,
    ) {
        return notebook_editor_outcome(item, error.into_editor_view());
    }
    // An empty left side names no new task.
    let left_prefix_len = arrow.start.saturating_sub(parent.start);
    if parent
        .text
        .get(..left_prefix_len)
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        let (message, rewrite) = editor_needs_new_task_message(
            &parent,
            &sources,
            EditorMergeNeeds::Empty,
        );
        let diagnostic = Diagnostic {
            severity: Severity::Error,
            code: super::merge_in::MERGE_IN_NEEDS_NEW_TASK_CODE,
            message,
            range: Some((arrow.start, arrow.end)),
            rewrite,
        };
        let mut item_parse = empty_editor_item(
            item,
            EditorMode::Incomplete,
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            vec![diagnostic],
        );
        item_parse.merge_in = None;
        return EditorItemOutcome {
            item: item_parse,
            declarations: Vec::new(),
        };
    }
    // Scope the masked view so the local borrow ends before we return.
    // Remap declarations to the original source inside the block.
    let (mut left_parse, left_declarations) = {
        let masked = masked_editor_source(item.source, arrow.start, parent.end);
        let view = editor_item_view(item, &masked);
        let outcome = parse_editor_item_without_transfer(
            &view,
            options,
            sase_has_tail_or_fence,
        );
        let remapped =
            remap_type_marker_declarations(outcome.declarations, item.source);
        (outcome.item, remapped)
    };
    if let Some(route) = left_parse.route.as_deref()
        && let Some(error) = super::notebook::notebook_task_route_error(
            options.notebook_policy,
            route,
            None,
            item.start,
        )
    {
        return notebook_editor_outcome(item, error.into_editor_view());
    }
    // Lexical `&`/`*`/`~`/`~~` source matches refuse first.
    if let Some(message) =
        editor_merge_source_also_marked_message(&left_parse, &sources)
    {
        let diagnostic = Diagnostic {
            severity: Severity::Error,
            code: super::merge_in::MERGE_IN_SOURCE_ALSO_MARKED_CODE,
            message,
            range: Some((
                sources
                    .first()
                    .map(|source| source.start)
                    .unwrap_or(arrow.start),
                sources.last().map(|source| source.end).unwrap_or(arrow.end),
            )),
            rewrite: None,
        };
        let mut item_parse = empty_editor_item(
            item,
            EditorMode::Incomplete,
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            vec![diagnostic],
        );
        item_parse.merge_in = None;
        return EditorItemOutcome {
            item: item_parse,
            declarations: Vec::new(),
        };
    }
    match classify_editor_merge_left(&left_parse, &parent) {
        EditorMergeNeeds::Allowed => {
            left_parse.spans.push(Span {
                start: arrow.start,
                end: arrow.end,
                kind: SpanKind::MergeInArrow,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            for source in &sources {
                left_parse.spans.push(Span {
                    start: source.start,
                    end: source.end,
                    kind: SpanKind::MergeInSource,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            left_parse.spans.sort_by_key(|span| (span.start, span.end));
            let merge_in = EditorMergeIn {
                arrow: EditorMergeInArrow {
                    start: arrow.start,
                    end: arrow.end,
                },
                sources: sources
                    .into_iter()
                    .map(|source| EditorMergeInSource {
                        start: source.start,
                        end: source.end,
                        marker: source.marker,
                        route: source.route,
                        block_id: source.block_id,
                    })
                    .collect(),
            };
            left_parse.merge_in = Some(merge_in);
            EditorItemOutcome {
                item: left_parse,
                declarations: left_declarations,
            }
        }
        needs => {
            let (message, rewrite) =
                editor_needs_new_task_message(&parent, &sources, needs);
            let diagnostic = Diagnostic {
                severity: Severity::Error,
                code: super::merge_in::MERGE_IN_NEEDS_NEW_TASK_CODE,
                message,
                range: Some((arrow.start, arrow.end)),
                rewrite,
            };
            let mut item_parse = empty_editor_item(
                item,
                EditorMode::Incomplete,
                None,
                None,
                None,
                Vec::new(),
                Vec::new(),
                vec![diagnostic],
            );
            item_parse.merge_in = None;
            EditorItemOutcome {
                item: item_parse,
                declarations: Vec::new(),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorMergeNeeds {
    Allowed,
    Empty,
    StartClose,
    Project,
    Existing,
    NoTask,
    TargetRun,
}

fn classify_editor_merge_left(
    parsed: &EditorItemParse,
    parent: &RawLine<'_>,
) -> EditorMergeNeeds {
    let left_trimmed = {
        let mut left_end = parent.text.len();
        for (index, _) in parent.text.char_indices() {
            if parent.text[index..].starts_with('<') {
                let before_ok = index == 0
                    || parent.text[..index]
                        .chars()
                        .next_back()
                        .is_some_and(|character| character.is_whitespace());
                if before_ok {
                    left_end = index;
                    break;
                }
            }
        }
        parent.text[..left_end].trim()
    };
    let is_empty = parsed.body.trim().is_empty()
        && parsed.route.is_none()
        && parsed.block_id.is_none()
        && parsed.section.is_none()
        && parsed.sub_bullets.is_empty()
        && parsed.dependencies.is_empty()
        && parsed.blocked_tasks.is_empty()
        && parsed.relations.is_empty();
    if is_empty && left_trimmed.is_empty() {
        return EditorMergeNeeds::Empty;
    }
    match parsed.mode {
        EditorMode::Task | EditorMode::SubBullet => EditorMergeNeeds::Allowed,
        EditorMode::PomodoroTask => {
            if parsed.pomodoro_start.is_none()
                && parsed.pomodoro_close.is_none()
            {
                EditorMergeNeeds::Allowed
            } else {
                EditorMergeNeeds::StartClose
            }
        }
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            EditorMergeNeeds::Project
        }
        EditorMode::TaskDependency
        | EditorMode::TaskToggle
        | EditorMode::TaskComplete => EditorMergeNeeds::Existing,
        EditorMode::TaskMove | EditorMode::TaskMerge => {
            EditorMergeNeeds::Existing
        }
        EditorMode::Incomplete => {
            // A target-run fan-out on the left is an existing-task shape;
            // other incompletes are empty/no-task based on body.
            if !parsed.targets.is_empty() {
                EditorMergeNeeds::TargetRun
            } else if parsed.body.trim().is_empty() {
                EditorMergeNeeds::Empty
            } else {
                EditorMergeNeeds::NoTask
            }
        }
        _ => EditorMergeNeeds::NoTask,
    }
}

fn editor_needs_new_task_message(
    parent: &RawLine<'_>,
    sources: &[super::merge_in::MergeInSource],
    needs: EditorMergeNeeds,
) -> (String, Option<DiagnosticRewrite>) {
    const PREFIX: &str = "< merges into the task this line creates";
    match needs {
        EditorMergeNeeds::Empty => (
            format!("{PREFIX}; name the new task before <"),
            None,
        ),
        EditorMergeNeeds::StartClose => (
            format!(
                "{PREFIX}; the new task must stay open to take in other tasks; start or close it in a later item"
            ),
            None,
        ),
        EditorMergeNeeds::Project => (
            format!(
                "{PREFIX}; a new project keeps tasks as tasks: list them as - ^id bullets to move them in"
            ),
            None,
        ),
        EditorMergeNeeds::Existing | EditorMergeNeeds::TargetRun => {
            let left = {
                let mut left_end = parent.text.len();
                for (index, _) in parent.text.char_indices() {
                    if parent.text[index..].starts_with('<') {
                        let before_ok = index == 0
                            || parent.text[..index]
                                .chars()
                                .next_back()
                                .is_some_and(|character| {
                                    character.is_whitespace()
                                });
                        if before_ok {
                            left_end = index;
                            break;
                        }
                    }
                }
                parent.text[..left_end].trim().to_string()
            };
            if super::transfer::is_single_destination_token(&left) {
                let sources_text = sources
                    .iter()
                    .map(|source| source.marker.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let replacement = format!("{sources_text} > {left}");
                // Preserve leading indentation.
                let leading_len =
                    parent.text.len() - parent.text.trim_start().len();
                let leading =
                    parent.text.get(..leading_len).unwrap_or("");
                let mut full_replacement = replacement;
                if !full_replacement.starts_with(leading)
                    && !leading.is_empty()
                {
                    full_replacement =
                        format!("{leading}{}", full_replacement.trim_start());
                }
                (
                    format!(
                        "{PREFIX}; {left} already exists. Write {sources_text} > {left}"
                    ),
                    Some(DiagnosticRewrite {
                        start: parent.start,
                        end: parent.end,
                        replacement: full_replacement,
                        label: "Use >".to_string(),
                    }),
                )
            } else {
                (
                    format!("{PREFIX}; this line names an existing task"),
                    None,
                )
            }
        }
        EditorMergeNeeds::NoTask => (
            format!("{PREFIX}; this line creates no task"),
            None,
        ),
        EditorMergeNeeds::Allowed => unreachable!(),
    }
}

fn editor_merge_source_also_marked_message(
    parsed: &EditorItemParse,
    sources: &[super::merge_in::MergeInSource],
) -> Option<String> {
    for source in sources {
        let route = source.route.to_ascii_lowercase();
        for dependency in &parsed.dependencies {
            if dependency.note.to_ascii_lowercase() == route
                && dependency.block_id == source.block_id
            {
                return Some(
                    "that source merges into the new task; it can't also be its prerequisite/dependent/relation"
                        .to_string(),
                );
            }
        }
        for blocked in &parsed.blocked_tasks {
            if blocked.note.to_ascii_lowercase() == route
                && blocked.block_id == source.block_id
            {
                return Some(
                    "that source merges into the new task; it can't also be its prerequisite/dependent/relation"
                        .to_string(),
                );
            }
        }
        for relation in &parsed.relations {
            if relation.note.to_ascii_lowercase() == route
                && relation.block_id == source.block_id
            {
                return Some(
                    "that source merges into the new task; it can't also be its prerequisite/dependent/relation"
                        .to_string(),
                );
            }
        }
    }
    None
}

fn parse_editor_item_without_transfer<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    if let Some(outcome) =
        try_parse_editor_target_run(item, options, sase_has_tail_or_fence)
    {
        return outcome;
    }
    parse_editor_item_singleton_with(item, options, sase_has_tail_or_fence)
}

fn parse_editor_transfer_item<'a>(
    item: &CaptureItem<'a>,
    scan: super::transfer::TransferScan,
) -> EditorItemOutcome<'a> {
    if let Some(list) = item.list.as_ref() {
        let parent = item.lines.first().map(|line| line.raw);
        let marker = parent.map(|line| line.text.trim()).unwrap_or_default();
        let header = list
            .section
            .as_deref()
            .map(|section| format!("@{}#{section}", list.route))
            .unwrap_or_else(|| format!("@{}", list.route));
        let suggestion =
            format!("give it its own item (a blank line, then `{marker}`)");
        let message = super::project_tasks::list_bullet_marker_error(
            &header,
            &format!("{}.md", list.route),
            marker,
            &suggestion,
        );
        return list_refusal_item(
            item,
            list,
            Some(("list_bullet_marker", message)),
            parent.map(|line| (line.start, line.end)),
        );
    }

    use super::transfer::TransferScan;
    let mut spans = Vec::new();
    let mut diagnostics = Vec::new();
    let (mode, route, section, block_id, needs) = match scan {
        TransferScan::Incomplete {
            sources,
            arrow,
            need,
            span,
            message,
        } => {
            spans.extend(sources.iter().map(transfer_source_span));
            spans.push(transfer_span(
                arrow.start,
                arrow.end,
                SpanKind::TransferArrow,
            ));
            let destination_range = if span == (arrow.start, arrow.end) {
                (arrow.end, arrow.end)
            } else {
                span
            };
            if need != super::transfer::TransferNeed::Task {
                spans.push(transfer_span(
                    destination_range.0,
                    destination_range.1,
                    SpanKind::TransferDestination,
                ));
            }
            add_incomplete_transfer_selector_span(
                &mut spans,
                item.source,
                destination_range,
                need,
            );
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "incomplete_transfer",
                message,
                range: Some(span),
                rewrite: None,
            });
            (
                EditorMode::Incomplete,
                None,
                None,
                None,
                vec![transfer_need(need)],
            )
        }
        TransferScan::Invalid {
            code,
            message,
            span,
        } => {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                message,
                range: Some(span),
                rewrite: None,
            });
            (EditorMode::Incomplete, None, None, None, Vec::new())
        }
        TransferScan::Refused {
            sources,
            arrow,
            code,
            message,
            span,
        } => {
            spans.extend(sources.iter().map(transfer_source_span));
            spans.push(transfer_span(
                arrow.start,
                arrow.end,
                SpanKind::TransferArrow,
            ));
            spans.push(transfer_span(
                span.0,
                span.1,
                SpanKind::TransferDestination,
            ));
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                message,
                range: Some(span),
                rewrite: None,
            });
            (EditorMode::Incomplete, None, None, None, Vec::new())
        }
        TransferScan::Valid {
            sources,
            arrow,
            destination,
        } => {
            spans.extend(sources.iter().map(transfer_source_span));
            spans.push(transfer_span(
                arrow.start,
                arrow.end,
                SpanKind::TransferArrow,
            ));
            spans.push(transfer_span(
                destination.start,
                destination.end,
                SpanKind::TransferDestination,
            ));
            add_transfer_selector_spans(&mut spans, &destination);
            let mode = match destination.kind {
                super::transfer::TransferDestinationKind::Note => {
                    EditorMode::TaskMove
                }
                _ => EditorMode::TaskMerge,
            };
            (
                mode,
                Some(destination.route),
                destination.drawer.or(destination.section),
                destination.block_id,
                Vec::new(),
            )
        }
        TransferScan::Unclaimed | TransferScan::Escaped { .. } => {
            unreachable!("only claimed transfer scans reach this parser")
        }
    };
    spans.sort_by_key(|span| (span.start, span.end));
    let item_parse = empty_editor_item(
        item,
        mode,
        route,
        section,
        block_id,
        needs,
        spans,
        diagnostics,
    );
    EditorItemOutcome {
        item: item_parse,
        declarations: Vec::new(),
    }
}

fn empty_editor_item(
    item: &CaptureItem<'_>,
    mode: EditorMode,
    route: Option<String>,
    section: Option<String>,
    block_id: Option<String>,
    needs: Vec<Need>,
    spans: Vec<Span>,
    diagnostics: Vec<Diagnostic>,
) -> EditorItemParse {
    EditorItemParse {
        index: item.index,
        start: item.start,
        end: item.end,
        line_start: item.line_start,
        line_end: item.line_end,
        body: String::new(),
        mode,
        route,
        section,
        block_id,
        needs,
        ref_listen: false,
        pomodoro_start: None,
        pomodoro_adjust: None,
        pomodoro_shift: None,
        pomodoro_split: None,
        pomodoro_merge: None,
        pomodoro_close: None,
        pomodoro_past: None,
        dependencies: Vec::new(),
        blocked_tasks: Vec::new(),
        relations: Vec::new(),
        dependency_target: None,
        task_complete: None,
        list: item.list.clone(),
        spans,
        diagnostics,
        sub_bullets: Vec::new(),
        has_local_destination: false,
        local_destination_markers: Vec::new(),
        drawer_bullet_target: None,
        targets: Vec::new(),
        merge_in: None,
        req_markers: Vec::new(),
        has_clip: false,
        sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        copied_lines: Vec::new(),
    }
}

fn transfer_source_span(source: &super::transfer::TransferSource) -> Span {
    transfer_span(source.start, source.end, SpanKind::TransferSource)
}

fn transfer_span(start: usize, end: usize, kind: SpanKind) -> Span {
    Span {
        start,
        end,
        kind,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    }
}

fn transfer_need(need: super::transfer::TransferNeed) -> Need {
    match need {
        super::transfer::TransferNeed::Destination => Need::TransferDestination,
        super::transfer::TransferNeed::Task => Need::TaskParent,
        super::transfer::TransferNeed::BlockId => Need::BlockId,
        super::transfer::TransferNeed::Drawer => Need::Drawer,
        super::transfer::TransferNeed::Section => Need::Section,
        super::transfer::TransferNeed::Record => Need::Record,
    }
}

fn add_incomplete_transfer_selector_span(
    spans: &mut Vec<Span>,
    source: &str,
    range: (usize, usize),
    need: super::transfer::TransferNeed,
) {
    let Some(token) = source.get(range.0..range.1) else {
        return;
    };
    if need == super::transfer::TransferNeed::Task {
        spans.push(transfer_span(
            range.0,
            range.1,
            SpanKind::InteractivePlaceholder,
        ));
        return;
    }
    let Some(hash) = token.find('#') else {
        if need == super::transfer::TransferNeed::BlockId
            && let Some(plus) = token.find('+')
        {
            let at = range.0 + plus + 1;
            spans.push(transfer_span(at, at, SpanKind::TaskBlockId));
        }
        return;
    };
    match need {
        super::transfer::TransferNeed::BlockId => {
            let end = range.0 + hash;
            let plus = token.find('+').map(|plus| range.0 + plus + 1);
            let start = plus.unwrap_or(end).min(end);
            spans.push(transfer_span(start, end, SpanKind::TaskBlockId));
        }
        super::transfer::TransferNeed::Drawer => {
            let start = range.0 + hash + 1;
            spans.push(transfer_span(start, range.1, SpanKind::Drawer));
        }
        super::transfer::TransferNeed::Section => {
            let start = range.0 + hash + 1;
            spans.push(transfer_span(start, range.1, SpanKind::Section));
        }
        super::transfer::TransferNeed::Destination
        | super::transfer::TransferNeed::Task
        | super::transfer::TransferNeed::Record => {}
    }
}

fn add_transfer_selector_spans(
    spans: &mut Vec<Span>,
    destination: &super::transfer::TransferDestination,
) {
    let Some(hash) = destination.marker.find('#') else {
        return;
    };
    let start = destination.start + hash + 1;
    let end = destination.end;
    if let Some(drawer) = destination.drawer.as_deref() {
        let title = if destination.drawer_exact {
            drawer.to_string()
        } else {
            super::place::format_notebook_section_create_title(drawer)
        };
        let key = crate::native::capture_drawers::drawer_key(&title);
        let mut span = transfer_span(start, end, SpanKind::Drawer);
        span.title = Some(title);
        span.key = Some(key);
        spans.push(span);
    } else if destination.section.is_some() {
        spans.push(transfer_span(start, end, SpanKind::Section));
    }
}

fn parse_editor_item_singleton_with<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    parse_editor_item_singleton_with_target_run(
        item,
        options,
        None,
        sase_has_tail_or_fence,
    )
}

fn parse_editor_item_singleton_with_target_run<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    target_run: Option<&super::item::TargetRunContext>,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    let hidden_note_tag_spans =
        super::record::record_note_hide_tag_spans(item, options.record_policy);
    let mut occurrences = super::type_marker::collect_item(item);
    occurrences.retain(|occurrence| {
        let span = occurrence.span();
        !hidden_note_tag_spans.contains(&(span.start, span.end))
    });
    let type_masked_source =
        super::type_marker::masked_source(item, &occurrences);
    let type_masked_item =
        super::type_marker::masked_item(item, &type_masked_source);
    let directive_occurrences = super::directive::collect_item_with_sase(
        &type_masked_item,
        options.sase_blocks,
    );
    let resolved =
        super::directive::resolve_item_scoped(&directive_occurrences).ok();
    let has_clip = resolved
        .as_ref()
        .and_then(|directives| directives.clip.clone())
        .is_some();
    let has_note = resolved.as_ref().is_some_and(|directives| directives.note);
    let has_listen = resolved
        .as_ref()
        .is_some_and(|directives| directives.listen);
    let has_template = resolved
        .as_ref()
        .is_some_and(|directives| directives.template);
    if let Some(list) = item.list.as_ref() {
        if has_template {
            return list_refusal_item(
                item,
                list,
                Some(("template_list", super::draft::template_list_error())),
                None,
            );
        }
        if has_note {
            let suggestion =
                list_bullet_marker_suggestion("%n", "", &list.route);
            let header = list_header_text(item, list);
            let file = format!("{}.md", list.route);
            return list_refusal_item(
                item,
                list,
                Some((
                    "list_bullet_marker",
                    list_bullet_marker_error(&header, &file, "%n", &suggestion),
                )),
                None,
            );
        }
        if has_listen {
            let suggestion =
                list_bullet_marker_suggestion("%l", "", &list.route);
            let header = list_header_text(item, list);
            let file = format!("{}.md", list.route);
            return list_refusal_item(
                item,
                list,
                Some((
                    "list_bullet_marker",
                    list_bullet_marker_error(&header, &file, "%l", &suggestion),
                )),
                None,
            );
        }
    }
    if occurrences.is_empty() && directive_occurrences.is_empty() {
        let mut outcome = parse_editor_item_inner(
            item,
            options,
            false,
            false,
            target_run,
            false,
            &[],
            sase_has_tail_or_fence,
        );
        attach_list_header_marker_diagnostic(item, &mut outcome.item);
        return outcome;
    }
    // Type markers and % directives are transparent to every existing
    // claim: run the established parse on the offset-preserving masked
    // view (marker bytes become spaces, so every range still indexes the
    // original draft), then re-slice borrowed declarations back to the
    // original text and attach each marker's spans, needs, and diagnostics.
    let masked_source = super::directive::masked_source(
        &type_masked_item,
        &directive_occurrences,
    );
    let skips = super::type_marker::marker_only_child_lines(item, &occurrences);
    let mut masked_item =
        super::directive::masked_item(&type_masked_item, &masked_source);
    masked_item
        .lines
        .retain(|line| !skips.contains(&(line.raw.start, line.raw.end)));
    let has_sase_op = sase_has_tail_or_fence
        || directive_occurrences
            .iter()
            .any(super::directive::is_sase_occurrence);
    let inner = parse_editor_item_inner(
        &masked_item,
        options,
        has_clip,
        has_listen,
        target_run,
        has_note,
        &directive_occurrences,
        has_sase_op,
    );
    let declarations =
        remap_type_marker_declarations(inner.declarations, item.source);
    let mut outcome = EditorItemOutcome {
        item: inner.item,
        declarations,
    };
    if has_note {
        apply_note_directive(&mut outcome.item);
    }
    attach_type_marker_metadata(&mut outcome.item, &occurrences, has_clip);
    attach_directive_metadata(
        &mut outcome.item,
        &directive_occurrences,
        options.task_tag_catalog(),
    );
    if has_listen {
        apply_listen_directive(&mut outcome.item);
    }
    if !has_note && !has_listen && !has_template {
        attach_list_header_marker_diagnostic(item, &mut outcome.item);
    }
    outcome
}

/// Target-run fan-in for the editor: reuse shared selection and the
/// existing classifier once per member, then combine into one
/// [`EditorItemParse`]. Leading/terminal selection matches execution;
/// `SeenMarkers` never flags the second member as a cross-line duplicate
/// because each member parses in its own masked view. Returns `None` when
/// the item holds no run and no refusal, so the singleton path runs.
fn try_parse_editor_target_run<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> Option<EditorItemOutcome<'a>> {
    let (run, refusal) = super::item::find_editor_target_run(item);
    let Some(run) = run else {
        let refusal = refusal?;
        let mut outcome = parse_editor_item_singleton_with(
            item,
            options,
            sase_has_tail_or_fence,
        );
        if let Some(diagnostic) =
            super::target_runs::editor_refusal_diagnostic(&refusal)
            && !outcome.item.diagnostics.iter().any(|existing| {
                existing.code == diagnostic.code
                    && existing.range == diagnostic.range
                    && existing.message == diagnostic.message
            })
        {
            outcome.item.diagnostics.push(diagnostic);
        }
        return Some(outcome);
    };
    let mut combined = combine_editor_target_members(
        item,
        &run,
        options,
        sase_has_tail_or_fence,
    );
    // Snooze takes one task: a fanned run carrying a `z:` refuses with the
    // same multi-target message `bob capture` fails with. Per-member
    // parses stayed quiet for this (see the fanned-run suppression in the
    // item finalization), so this is the single failure.
    if run.selection.members.len() > 1
        && let Some(intent) = run.terminal_markers.snooze.as_ref()
        && let Some(span) = intent.span
        && !combined
            .item
            .diagnostics
            .iter()
            .any(|existing| existing.code == super::snooze::INVALID_SNOOZE_CODE)
    {
        combined.item.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: super::snooze::INVALID_SNOOZE_CODE,
            message: super::snooze::snooze_multi_target_error(),
            range: Some(span),
            rewrite: None,
        });
    }
    if let Some(diagnostic) =
        retired_priority_marker_diagnostic(&run.terminal_markers)
        && !combined.item.diagnostics.iter().any(|existing| {
            existing.code == diagnostic.code
                && existing.range == diagnostic.range
                && existing.message == diagnostic.message
        })
    {
        combined.item.diagnostics.push(diagnostic);
    }
    if let Some(refusal) = refusal
        && let Some(diagnostic) =
            super::target_runs::editor_refusal_diagnostic(&refusal)
        && !combined.item.diagnostics.iter().any(|existing| {
            existing.code == diagnostic.code
                && existing.range == diagnostic.range
                && existing.message == diagnostic.message
        })
    {
        combined.item.diagnostics.push(diagnostic);
    }
    Some(combined)
}

/// Parse every member view through the established singleton pipeline and
/// merge into one item. Each view masks every other run member with spaces,
/// so absolute byte offsets never shift and each member's classifier runs
/// exactly like its single-target equivalent. Shared spans, diagnostics,
/// and sub-bullets deduplicate by value; member-specific spans and exact
/// diagnostics are all kept. Legacy mode/route/section/block-ID,
/// dependency owner, type-marker subject, and drawer target stay the first
/// member's values; every local destination marker is retained.
fn combine_editor_target_members<'a>(
    item: &CaptureItem<'a>,
    run: &super::item::TargetRunContext,
    options: &EditorParseOptions<'_>,
    sase_has_tail_or_fence: bool,
) -> EditorItemOutcome<'a> {
    let mut members: Vec<EditorItemOutcome<'a>> = Vec::new();
    for index in 0..run.selection.members.len() {
        let masked_source =
            super::target_runs::masked_source_for_member_with_terminals(
                item.source,
                &run.selection.members,
                index,
                &run.terminal_spans,
            );
        let lines = item
            .lines
            .iter()
            .map(|line| ItemLine {
                raw: RawLine {
                    text: masked_source
                        .get(line.raw.start..line.raw.end)
                        .unwrap_or(""),
                    start: line.raw.start,
                    end: line.raw.end,
                },
                line_number: line.line_number,
            })
            .collect::<Vec<_>>();
        let view = CaptureItem {
            source: masked_source.as_str(),
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            lines,
            list: item.list.clone(),
            sase_fences: item.sase_fences.clone(),
            sase_recipe_lines: item.sase_recipe_lines.clone(),
        };
        let parsed = parse_editor_item_singleton_with_target_run(
            &view,
            options,
            Some(run),
            sase_has_tail_or_fence,
        );
        let declarations =
            remap_type_marker_declarations(parsed.declarations, item.source);
        members.push(EditorItemOutcome {
            item: parsed.item,
            declarations,
        });
    }
    let Some(first) = members.first() else {
        return parse_editor_item_singleton_with(
            item,
            options,
            sase_has_tail_or_fence,
        );
    };
    let mut needs: Vec<Need> = Vec::new();
    for outcome in &members {
        for need in &outcome.item.needs {
            if !needs.contains(need) {
                needs.push(*need);
            }
        }
    }
    let mut spans: Vec<Span> = Vec::new();
    for outcome in &members {
        for span in &outcome.item.spans {
            if !spans.contains(span) {
                spans.push(span.clone());
            }
        }
    }
    spans.sort_by_key(|span| (span.start, span.end));
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for outcome in &members {
        for diagnostic in &outcome.item.diagnostics {
            if !diagnostics.iter().any(|existing| {
                existing.code == diagnostic.code
                    && existing.range == diagnostic.range
                    && existing.message == diagnostic.message
                    && existing.severity == diagnostic.severity
            }) {
                diagnostics.push(diagnostic.clone());
            }
        }
    }
    let mut sub_bullets: Vec<AuthoredSubBullet> = Vec::new();
    for outcome in &members {
        for bullet in &outcome.item.sub_bullets {
            if !sub_bullets.contains(bullet) {
                sub_bullets.push(bullet.clone());
            }
        }
    }
    let mut local_destination_markers: Vec<LocalDestinationMarker> = Vec::new();
    for outcome in &members {
        for marker in &outcome.item.local_destination_markers {
            if !local_destination_markers.contains(marker) {
                local_destination_markers.push(marker.clone());
            }
        }
    }
    let targets = run
        .selection
        .members
        .iter()
        .zip(members.iter())
        .map(|(member, outcome)| EditorTarget {
            start: member.start,
            end: member.end,
            marker: member.marker_text.clone(),
            mode: outcome.item.mode,
            route: outcome.item.route.clone(),
            block_id: outcome.item.block_id.clone(),
            section: outcome.item.section.clone(),
        })
        .collect::<Vec<_>>();
    let declarations = first.declarations.clone();
    let item = EditorItemParse {
        index: first.item.index,
        start: first.item.start,
        end: first.item.end,
        line_start: first.item.line_start,
        line_end: first.item.line_end,
        body: first.item.body.clone(),
        mode: first.item.mode,
        route: first.item.route.clone(),
        section: first.item.section.clone(),
        block_id: first.item.block_id.clone(),
        needs,
        ref_listen: first.item.ref_listen,
        pomodoro_start: first.item.pomodoro_start.clone(),
        pomodoro_adjust: first.item.pomodoro_adjust.clone(),
        pomodoro_shift: first.item.pomodoro_shift.clone(),
        pomodoro_split: first.item.pomodoro_split.clone(),
        pomodoro_merge: first.item.pomodoro_merge.clone(),
        pomodoro_close: first.item.pomodoro_close.clone(),
        pomodoro_past: first.item.pomodoro_past.clone(),
        dependencies: first.item.dependencies.clone(),
        blocked_tasks: first.item.blocked_tasks.clone(),
        relations: first.item.relations.clone(),
        dependency_target: first.item.dependency_target.clone(),
        task_complete: first.item.task_complete.clone(),
        list: first.item.list.clone(),
        spans,
        diagnostics,
        sub_bullets,
        has_local_destination: members
            .iter()
            .any(|outcome| outcome.item.has_local_destination),
        local_destination_markers,
        drawer_bullet_target: first.item.drawer_bullet_target.clone(),
        targets,
        merge_in: None,
        req_markers: Vec::new(),
        has_clip: members.iter().any(|outcome| outcome.item.has_clip),
        sase_block: super::sase_block::SaseBlockIntent::NoEdit,
        copied_lines: first.item.copied_lines.clone(),
    };
    EditorItemOutcome { item, declarations }
}

/// Refuse two equal task IDs inside one capture list, mirroring the
/// execution `duplicate_project_task_id` refusal: the diagnostic lands on
/// the second bullet and names both draft lines, with the ID token's range.
fn attach_list_duplicate_id_diagnostics(
    outcomes: &mut [EditorItemOutcome<'_>],
) {
    let mut seen: Vec<(usize, usize, String, usize)> = Vec::new();
    for outcome in outcomes.iter_mut() {
        let Some(list) = outcome
            .item
            .list
            .as_ref()
            .filter(|list| !list.ownerless && list.kind == ListKind::Tasks)
        else {
            continue;
        };
        let Some(block_id) = outcome.item.block_id.clone() else {
            continue;
        };
        if let Some((_, _, _, first_line)) = seen.iter().find(|seen| {
            seen.0 == list.header_start
                && seen.1 == list.header_end
                && seen.2.eq_ignore_ascii_case(&block_id)
        }) {
            let first_line = *first_line;
            let range = duplicate_id_token_range(&outcome.item.spans);
            outcome.item.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "duplicate_project_task_id",
                message: duplicate_project_task_id_error(
                    &block_id,
                    first_line,
                    outcome.item.line_start,
                ),
                range,
                rewrite: None,
            });
            continue;
        }
        seen.push((
            list.header_start,
            list.header_end,
            block_id,
            outcome.item.line_start,
        ));
    }
}

/// The ID token's range: the block-ID span widened left over its `:` link
/// sigil when one directly precedes it.
fn duplicate_id_token_range(spans: &[Span]) -> Option<(usize, usize)> {
    let block = spans
        .iter()
        .find(|span| span.kind == SpanKind::ProjectTaskBlockId)?;
    let start = spans
        .iter()
        .filter(|span| {
            span.kind == SpanKind::ProjectTaskLinkMarker
                && span.end == block.start
        })
        .map(|span| span.start)
        .min()
        .unwrap_or(block.start);
    Some((start, block.end))
}

/// A route marker plus only item-wide markers on the first line with
/// bullets below: the header must stand alone. Mirrors the execution
/// `list_header_marker` refusal with the same code and copy.
fn attach_list_header_marker_diagnostic(
    item: &CaptureItem<'_>,
    parsed: &mut EditorItemParse,
) {
    if parsed.list.is_some() {
        return;
    }
    if !matches!(parsed.mode, EditorMode::Task | EditorMode::Bullet) {
        return;
    }
    // Either the marker was selected and the body emptied, or a bare
    // `@route` stayed literal (its trailing markers extracted first).
    let body_empty = parsed.body.trim().is_empty();
    let body_is_bare_header = !body_empty
        && parsed.route.is_none()
        && item.lines.first().is_some_and(|parent| {
            parent.raw.text.split_whitespace().next()
                == Some(parsed.body.trim())
        });
    if !body_empty && !body_is_bare_header {
        return;
    }
    if !parsed.dependencies.is_empty()
        || !parsed.blocked_tasks.is_empty()
        || !parsed.relations.is_empty()
    {
        return;
    }
    let Some(first) = parsed
        .sub_bullets
        .iter()
        .find(|bullet| bullet.depth.is_first())
    else {
        return;
    };
    let Some(parent) = item.lines.first() else {
        return;
    };
    let mut tokens = parent.raw.text.split_whitespace();
    let Some(first_token) = tokens.next() else {
        return;
    };
    let Some(stray) = tokens.next() else {
        return;
    };
    let marker_text = parsed
        .local_destination_markers
        .first()
        .map(|marker| marker.text.as_str())
        .unwrap_or("");
    // Either the marker was selected, or a bare `@route` stayed literal.
    let first_is_header =
        super::tokens::parse_terminal_route_token(first_token)
            .ok()
            .flatten()
            .is_some_and(|route| {
                matches!(
                    route.kind,
                    CaptureKind::Task | CaptureKind::Bullet { .. }
                )
            });
    if first_token != marker_text && !first_is_header {
        return;
    }
    if parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "list_header_marker")
    {
        return;
    }
    // Underline the marker that must move to the bullet: the second token
    // on the header line, located after the header marker itself.
    let range = parent.raw.text.find(first_token).and_then(|token_start| {
        let search_from = token_start + first_token.len();
        parent.raw.text[search_from..].find(stray).map(|offset| {
            let start = parent.raw.start + search_from + offset;
            (start, start + stray.len())
        })
    });
    let message = if super::clip_placement::is_clip_token(stray) {
        super::project_tasks::list_header_clip_marker_error(first_token)
    } else {
        list_header_marker_error(first_token, stray, first.body.trim())
    };
    parsed.diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: "list_header_marker",
        message,
        range,
        rewrite: None,
    });
}

fn apply_note_directive(parsed: &mut EditorItemParse) {
    if parsed.mode == EditorMode::PomodoroNote {
        return;
    }
    if parsed.route.is_some() || parsed.has_local_destination {
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "pomodoro_note_conflict",
            message: pomodoro_note_route_conflict_error(),
            range: None,
            rewrite: None,
        });
        return;
    }
    parsed.mode = EditorMode::PomodoroNote;
    // A Pomodoro note's bullets are note lines, never drawers.
    parsed.drawer_bullet_target = None;
    parsed.route = None;
    parsed.section = None;
    parsed.block_id = None;
    parsed.has_local_destination = false;
    parsed.local_destination_markers.clear();
}

fn apply_listen_directive(parsed: &mut EditorItemParse) {
    if parsed.mode == EditorMode::Ref && parsed.ref_listen {
        return;
    }
    // `%l` only applies to bare-URL reference items; anything else gets
    // the directive error instead of silently capturing as a task.
    if parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "directive_not_applicable")
    {
        return;
    }
    let range = parsed
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::Directive)
        .map(|span| (span.start, span.end));
    parsed.diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: "directive_not_applicable",
        message: super::directive::directive_not_applicable_error(),
        range,
        rewrite: None,
    });
}

/// Re-slice borrowed global declarations back to the original draft text.
/// Masking preserves byte offsets, so only the borrowed slices change.
fn remap_type_marker_declarations<'a>(
    declarations: Vec<GlobalDeclarationToken<'_>>,
    source: &'a str,
) -> Vec<GlobalDeclarationToken<'a>> {
    declarations
        .into_iter()
        .filter_map(|declaration| {
            Some(GlobalDeclarationToken {
                token: Token {
                    text: source
                        .get(declaration.token.start..declaration.token.end)?,
                    start: declaration.token.start,
                    end: declaration.token.end,
                },
                line_number: declaration.line_number,
            })
        })
        .collect()
}

/// Attach one item's collected type marker to its masked editor parse:
/// a whole-token `task_type` span for every marker token, then the same
/// precedence execution uses — duplicates, then incomplete/invalid shapes,
/// then the subject judgment. Query, dependency, and other incomplete modes
/// keep their own needs: only the span is added there.
fn attach_type_marker_metadata(
    parsed: &mut EditorItemParse,
    occurrences: &[super::type_marker::TypeMarkerOccurrence],
    has_clip: bool,
) {
    use super::type_marker::{
        invalid_marker_error, needs_task_error,
        type_marker_not_applicable_error, TypeMarkerOccurrence,
    };
    let markers = occurrences
        .iter()
        .filter(|occurrence| occurrence.is_marker())
        .collect::<Vec<_>>();
    if markers.is_empty() {
        return;
    }
    let mut seen = SeenMarkers::default();
    for marker in &markers {
        let span = marker.span();
        seen.absorb_type_marker(
            (span.start, span.end),
            &mut parsed.diagnostics,
        );
        parsed.spans.push(Span {
            start: span.start,
            end: span.end,
            kind: SpanKind::TaskType,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    // Like execution, duplicates refuse before any subject judgment.
    if markers.len() > 1 {
        parsed.spans.sort_by_key(|span| (span.start, span.end));
        return;
    }
    match markers[0] {
        TypeMarkerOccurrence::Complete(marker) => {
            // A link-close form refuses as a close gesture, not as an
            // existing link.
            if parsed.mode == EditorMode::PomodoroLink
                && parsed.pomodoro_close.is_some()
            {
                parsed.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "type_marker_not_applicable",
                    message: type_marker_not_applicable_error(
                        &marker.name,
                        super::type_marker::TypeMarkerSubject::Close,
                    ),
                    range: Some((marker.span.start, marker.span.end)),
                    rewrite: None,
                });
                parsed.spans.sort_by_key(|span| (span.start, span.end));
                return;
            }
            // A relationship-only SubBullet owner accepts the marker.
            // A note-less SubBullet whose notes come from first-level
            // bullets or a clip directive retypes the target the same way.
            let has_first_level_notes = parsed
                .sub_bullets
                .iter()
                .any(|bullet| bullet.depth.is_first());
            let relationship_sub_bullet = parsed.mode == EditorMode::SubBullet
                && parsed.body.trim().is_empty()
                && (parsed.sub_bullets.is_empty()
                    && matches!(
                        parsed.dependency_target.as_ref(),
                        Some(target) if target.kind
                            == DependencyTargetKind::ExistingTask
                    )
                    || has_first_level_notes
                    || has_clip);
            // A form with no body never parses masked: execution fails it
            // with missing text, so the marker needs a task instead of
            // refusing a capture that does not exist yet.
            let needs_task_instead = parsed.body.trim().is_empty()
                && parsed.pomodoro_close.is_none()
                && !relationship_sub_bullet
                && matches!(
                    parsed.mode,
                    EditorMode::Task
                        | EditorMode::PomodoroTask
                        | EditorMode::Bullet
                        | EditorMode::SubBullet
                        | EditorMode::ProjectNote
                        | EditorMode::PomodoroProjectNote
                );
            if needs_task_instead {
                parsed.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "type_marker_needs_task",
                    message: needs_task_error(Some(&marker.name)),
                    range: Some((marker.span.start, marker.span.end)),
                    rewrite: None,
                });
                if !parsed.needs.contains(&Need::Task) {
                    parsed.needs.push(Need::Task);
                }
            } else if !relationship_sub_bullet
                && let Some(subject) = type_marker_subject_for_editor(
                    parsed.mode,
                    parsed.pomodoro_close.is_some(),
                )
            {
                parsed.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "type_marker_not_applicable",
                    message: type_marker_not_applicable_error(
                        &marker.name,
                        subject,
                    ),
                    range: Some((marker.span.start, marker.span.end)),
                    rewrite: None,
                });
            }
        }
        TypeMarkerOccurrence::Incomplete { .. } => {
            if !parsed.needs.contains(&Need::TaskType) {
                parsed.needs.push(Need::TaskType);
            }
            parsed.mode = EditorMode::Incomplete;
        }
        TypeMarkerOccurrence::Invalid { raw, .. } => {
            let span = markers[0].span();
            parsed.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_type_marker",
                message: invalid_marker_error(raw),
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
        TypeMarkerOccurrence::Escaped { .. } => {}
    }
    parsed.spans.sort_by_key(|span| (span.start, span.end));
}

fn attach_drawer_bullet_metadata(
    item: &CaptureItem<'_>,
    mode: &mut EditorMode,
    parent_body: &str,
    glued_section: Option<&str>,
    needs: &mut Vec<Need>,
    spans: &mut Vec<Span>,
    diagnostics: &mut Vec<Diagnostic>,
    sub_bullets: &mut [AuthoredSubBullet],
    known_drawer_keys: Option<&std::collections::HashSet<String>>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
) {
    use super::drawer_bullet::{
        bold_container_parts, editor_drawer_bullet_position_error,
        empty_bold_container_error, first_level_groups, is_under_task_mode,
        scan_leading, DrawerBulletHit,
    };
    use crate::native::capture_drawers::{drawer_key, reserved_selector_error};

    let has_first_level =
        sub_bullets.iter().any(|bullet| bullet.depth.is_first());
    let is_glued = glued_section.is_some_and(|section| !section.is_empty());
    // A note-less `@route+id` item with first-level bullets files each
    // bullet as its own note, so the existing target is an under-task
    // position for drawer bullets. Glued drawer items stay
    // not-under-task: every bullet already lives inside that drawer.
    let under_task = is_under_task_mode(*mode)
        || (*mode == EditorMode::SubBullet
            && parent_body.trim().is_empty()
            && !is_glued
            && has_first_level);
    let project_note_sections = matches!(
        *mode,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
    );
    let container_header_position = under_task || project_note_sections;
    // Managed names (`TASKS`, `SCHEDULE LOG`, …) and structural H2 names
    // (`Snoozed`, `Pomodoros`, status groups) are refused as task drawers
    // and as existing-target sections, but a newly created project note
    // owns its structural headings, so `- TASKS` there is a valid merge.
    // Near-duplicates depend on the vault and are left to the commit-time
    // resolver.
    let reserved_applies = under_task
        && !matches!(
            *mode,
            EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
        );
    let mut authored_lines: Vec<(AuthoredDepth, &str, usize, usize, usize)> =
        Vec::new();
    for line in item.lines.iter().skip(1) {
        let AuthoredLineClass::Item(authored) =
            classify_authored_line_capped(line.raw, TWO_LEVEL_CAP)
        else {
            continue;
        };
        authored_lines.push((
            authored.depth,
            authored.body,
            authored.body_start,
            line.raw.start,
            line.raw.end,
        ));
    }

    let mut index = 0usize;
    while index < authored_lines.len() {
        if !authored_lines[index].0.is_first() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < authored_lines.len()
            && authored_lines[index].0.is_nested()
        {
            index += 1;
        }
        let nested = index - start > 1;
        let (_, body_text, body_start, line_start, line_end) =
            authored_lines[start];
        // A drawer holding only a clip is not empty: the clipboard rows
        // become its content, so the header asks for no nested notes.
        let header_has_clip = super::clip_placement::clip_request_in_range(
            directive_occurrences,
            line_start,
            line_end,
        )
        .is_some();
        match scan_leading(body_text, body_start) {
            Some(DrawerBulletHit::Complete {
                span,
                selector,
                title,
                key,
                leftover,
            }) => {
                spans.push(Span {
                    start: span.start,
                    end: span.end,
                    kind: SpanKind::Drawer,
                    project_note: None,
                    title: Some(title),
                    key: Some(key),
                    section_action: None,
                });
                if !leftover.is_empty() {
                    continue;
                }
                if !under_task {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "drawer_bullet_position",
                        message: editor_drawer_bullet_position_error(
                            *mode,
                            parent_body,
                            glued_section,
                        ),
                        range: Some((span.start, span.end)),
                        rewrite: None,
                    });
                    continue;
                }
                if reserved_applies
                    && let Some(error) =
                        reserved_selector_error(&selector.text, selector.exact)
                {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: error.code,
                        message: error.message,
                        range: Some((span.start, span.end)),
                        rewrite: None,
                    });
                }
                if !nested && !header_has_clip {
                    if !needs.contains(&Need::DrawerNotes) {
                        needs.push(Need::DrawerNotes);
                    }
                    *mode = EditorMode::Incomplete;
                }
            }
            Some(DrawerBulletHit::Incomplete { span }) => {
                spans.push(Span {
                    start: span.start,
                    end: span.end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                if !needs.contains(&Need::Drawer) {
                    needs.push(Need::Drawer);
                }
                *mode = EditorMode::Incomplete;
            }
            Some(DrawerBulletHit::Invalid { .. })
            | Some(DrawerBulletHit::Escaped { .. })
            | None => {
                let title = body_text.trim();
                let key_matches_catalog = known_drawer_keys
                    .is_some_and(|keys| keys.contains(&drawer_key(title)));
                if container_header_position && nested && key_matches_catalog {
                    let leading =
                        body_text.len() - body_text.trim_start().len();
                    let start = body_start + leading;
                    let end = start + title.len();
                    diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "caps_drawer_retired",
                        message: format!(
                            "plain bullet `{title}` matches a known drawer name; write `- **{title}**` with nested notes if you intend a drawer"
                        ),
                        range: Some((start, end)),
                        rewrite: None,
                    });
                }
                if under_task {
                    let trimmed = body_text.trim();
                    if trimmed == "****" {
                        let leading =
                            body_text.len() - body_text.trim_start().len();
                        let marker_start = body_start + leading;
                        spans.push(Span {
                            start: marker_start,
                            end: marker_start + 2,
                            kind: SpanKind::DrawerMarker,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                        spans.push(Span {
                            start: marker_start + 2,
                            end: marker_start + 4,
                            kind: SpanKind::DrawerMarker,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                        spans.push(Span {
                            start: marker_start + 2,
                            end: marker_start + 2,
                            kind: SpanKind::InteractivePlaceholder,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                        if !needs.contains(&Need::Drawer) {
                            needs.push(Need::Drawer);
                        }
                        *mode = EditorMode::Incomplete;
                        continue;
                    }
                    if let Some(parts) =
                        bold_container_parts(body_text, body_start)
                    {
                        let task_drawer = !project_note_sections;
                        if task_drawer
                            && crate::native::capture_drawers::can_create_drawer(
                                &parts.title,
                                true,
                            )
                            .is_err()
                        {
                            continue;
                        }
                        for range in parts.marker_ranges {
                            spans.push(Span {
                                start: range.start,
                                end: range.end,
                                kind: SpanKind::DrawerMarker,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                        spans.push(Span {
                            start: parts.title_range.start,
                            end: parts.title_range.end,
                            kind: SpanKind::DrawerBullet,
                            project_note: None,
                            title: Some(parts.title.clone()),
                            key: Some(
                                crate::native::capture_drawers::drawer_key(
                                    &parts.title,
                                ),
                            ),
                            section_action: None,
                        });
                        if !nested && !header_has_clip {
                            diagnostics.push(Diagnostic {
                                severity: Severity::Error,
                                code: "empty_drawer_bullet",
                                message: empty_bold_container_error(
                                    &parts.title,
                                ),
                                range: Some((
                                    parts.title_range.start,
                                    parts.title_range.end,
                                )),
                                rewrite: None,
                            });
                            if !needs.contains(&Need::DrawerNotes) {
                                needs.push(Need::DrawerNotes);
                            }
                            *mode = EditorMode::Incomplete;
                        }
                    }
                }
            }
        }
    }

    if !under_task || project_note_sections {
        return;
    }
    for (start, end) in first_level_groups(sub_bullets) {
        if sub_bullets[start].drawer.is_some() {
            continue;
        }
        // A drawer holding only a clip is not empty: like execution,
        // the clipboard rows become its content.
        let clip_only = end - start == 1 && sub_bullets[start].clip.is_some();
        if (end - start > 1 || clip_only)
            && let Some(parts) =
                bold_container_parts(&sub_bullets[start].body, 0)
            && crate::native::capture_drawers::can_create_drawer(
                &parts.title,
                true,
            )
            .is_ok()
        {
            sub_bullets[start].drawer = Some(DrawerSelector {
                text: parts.title,
                exact: true,
            });
        }
    }
}

fn attach_directive_metadata(
    parsed: &mut EditorItemParse,
    occurrences: &[super::directive::DirectiveOccurrence],
    tag_catalog: &TaskTagCatalog,
) {
    let markers = occurrences
        .iter()
        .filter(|occurrence| occurrence.is_marker())
        .collect::<Vec<_>>();
    if markers.is_empty() {
        return;
    }
    for marker in &markers {
        if super::directive::is_sase_occurrence(marker) {
            continue;
        }
        let tag_spans = super::directive::task_tag_spans(marker);
        if !tag_spans.is_empty() {
            for (kind, start, end) in tag_spans {
                if !parsed.spans.iter().any(|existing| {
                    existing.start == start
                        && existing.end == end
                        && existing.kind == kind
                }) {
                    parsed.spans.push(Span {
                        start,
                        end,
                        kind,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
            attach_incomplete_task_tag(parsed, marker);
            continue;
        }
        let span = marker.span();
        let kind = match marker {
            super::directive::DirectiveOccurrence::Complete {
                kind, ..
            } => super::directive::task_span_kind(kind)
                .unwrap_or(SpanKind::Directive),
            super::directive::DirectiveOccurrence::Invalid { raw, .. } => {
                task_span_kind_for_raw(raw).unwrap_or(SpanKind::Directive)
            }
            _ => SpanKind::Directive,
        };
        if kind != SpanKind::Directive
            && parsed.spans.iter().any(|existing| {
                existing.start == span.start
                    && existing.end == span.end
                    && existing.kind == kind
            })
        {
            continue;
        }
        parsed.spans.push(Span {
            start: span.start,
            end: span.end,
            kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    match super::directive::resolve_item_scoped(occurrences) {
        Ok(directives) => {
            if directives.clip.is_some() {
                attach_clip_incompatible_kind(parsed);
            }
        }
        Err((message, code, span)) => {
            if code == "duplicate_capture_marker" {
                parsed.diagnostics.push(duplicate_capture_marker_diagnostic(
                    message,
                    (span.start, span.end),
                ));
            } else if code == "incomplete_directive" {
                if !parsed.needs.contains(&Need::Directive) {
                    parsed.needs.push(Need::Directive);
                }
                parsed.mode = EditorMode::Incomplete;
            } else {
                // An unclaimed `%<word>` naming a catalog tag teaches the
                // `%o:<tag>` directive, with a one-click rewrite.
                let taught = super::directive::taught_unknown_directive(
                    occurrences,
                    &span,
                    tag_catalog,
                );
                let (message, rewrite) = match taught {
                    Some((message, replacement)) => (
                        message,
                        Some(DiagnosticRewrite {
                            start: span.start,
                            end: span.end,
                            label: format!("use {replacement}"),
                            replacement,
                        }),
                    ),
                    None => (
                        message,
                        super::directive::invalid_directive_rewrite(
                            occurrences,
                            &span,
                        )
                        .map(|replacement| {
                            DiagnosticRewrite {
                                start: span.start,
                                end: span.end,
                                label: format!("use {replacement}"),
                                replacement,
                            }
                        }),
                    ),
                };
                parsed.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code,
                    message,
                    range: Some((span.start, span.end)),
                    rewrite,
                });
            }
        }
    }
    parsed.spans.sort_by_key(|span| (span.start, span.end));
}

/// An incomplete `%o` / `%o:` keeps the item open: the editor needs a tag
/// name, never an error. Bare `%o` also gets an info diagnostic whose
/// rewrite is the one-click `%o:off` transition fix.
fn attach_incomplete_task_tag(
    parsed: &mut EditorItemParse,
    occurrence: &super::directive::DirectiveOccurrence,
) {
    let super::directive::DirectiveOccurrence::Complete {
        kind: super::directive::DirectiveKind::TaskTag { name: None, bare },
        span,
    } = occurrence
    else {
        return;
    };
    if !parsed.needs.contains(&Need::TaskTag) {
        parsed.needs.push(Need::TaskTag);
    }
    parsed.mode = EditorMode::Incomplete;
    if *bare {
        let replacement = super::directive::bare_task_tag_rewrite();
        parsed.diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: super::directive::INCOMPLETE_TASK_TAG_CODE,
            message: super::directive::bare_task_tag_info(),
            range: Some((span.start, span.end)),
            rewrite: Some(DiagnosticRewrite {
                start: span.start,
                end: span.end,
                label: format!("use {replacement}"),
                replacement,
            }),
        });
    }
}

fn task_span_kind_for_raw(raw: &str) -> Option<SpanKind> {
    if raw.starts_with("%s") {
        Some(SpanKind::Schedule)
    } else if raw.starts_with("%p") {
        Some(SpanKind::Priority)
    } else if raw.starts_with("%z") {
        Some(SpanKind::Snooze)
    } else if raw.starts_with("%f") {
        Some(SpanKind::Fresh)
    } else if raw.starts_with("%o") {
        Some(SpanKind::TaskTagSigil)
    } else {
        None
    }
}

fn attach_clip_incompatible_kind(parsed: &mut EditorItemParse) {
    if parsed.diagnostics.iter().any(|diagnostic| {
        matches!(
            diagnostic.code,
            "invalid_pomodoro_link"
                | "unsupported_explicit_toggle"
                | "relationship_needs_text"
                | "invalid_snooze"
        )
    }) {
        return;
    }
    // Project notes admit per-row `%c` sites: the parent line still
    // refuses, but child rows, nested lines, and bold sections place
    // line-owned clips. The per-site pass below owns those judgments.
    if matches!(
        parsed.mode,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
    ) {
        return;
    }
    // `%c` is line-owned: a multi-note `@route+id` places each line's
    // clip beneath that line, and a non-close link files its clip notes
    // on the linked task. Only a link close still refuses.
    let snooze_drop = parsed.mode == EditorMode::PomodoroLink
        && parsed
            .spans
            .iter()
            .any(|span| span.kind == SpanKind::Snooze);
    let (code, message) = match parsed.mode {
        // `@route:id!` drops a snooze and writes no notes: refuse with
        // execution's existing-task snooze sentence and code.
        EditorMode::PomodoroLink if snooze_drop => (
            super::snooze::INVALID_SNOOZE_CODE,
            super::snooze::snooze_existing_clip_error(),
        ),
        EditorMode::PomodoroLink if parsed.pomodoro_close.is_some() => (
            "invalid_pomodoro_link",
            POMODORO_LINK_CLIP_CONFLICT_ERROR.to_string(),
        ),
        EditorMode::PomodoroSplit => (
            "invalid_pomodoro_split",
            "Pomodoro split `=/` cannot be combined with %c; capture the split alone"
                .to_string(),
        ),
        EditorMode::PomodoroMerge => (
            "invalid_pomodoro_merge",
            "Pomodoro merge `=*` cannot be combined with %c; capture the merge alone"
                .to_string(),
        ),
        EditorMode::PomodoroAdjust => (
            "invalid_pomodoro_adjust",
            "Pomodoro adjustment `+N`/`-N` cannot be combined with %c; capture the adjustment alone"
                .to_string(),
        ),
        EditorMode::PomodoroShift => (
            "invalid_pomodoro_shift",
            "Pomodoro shift `++N`/`--N` cannot be combined with %c; capture the shift alone"
                .to_string(),
        ),
        EditorMode::PomodoroStart => (
            "invalid_pomodoro_start",
            "Pomodoro start `=<X>` cannot be combined with %c; capture the start alone"
                .to_string(),
        ),
        EditorMode::TaskComplete => (
            "invalid_task_complete",
            "task complete cannot be combined with %c".to_string(),
        ),
        _ => return,
    };
    let range = parsed
        .spans
        .iter()
        .find_map(|span| {
            matches!(
                span.kind,
                SpanKind::ActiveTaskRoute | SpanKind::PomodoroRoute
            )
            .then_some(span.start)
        })
        .and_then(|start| {
            parsed
                .spans
                .iter()
                .rev()
                .find(|span| {
                    matches!(
                        span.kind,
                        SpanKind::ActiveTaskBlockId
                            | SpanKind::PomodoroBlockId
                            | SpanKind::ActiveTaskRoute
                            | SpanKind::PomodoroRoute
                    )
                })
                .map(|span| (start, span.end))
        })
        .or_else(|| {
            parsed.spans.iter().find_map(|span| {
                (span.kind == SpanKind::Directive)
                    .then_some((span.start, span.end))
            })
        });
    parsed.diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code,
        message,
        range,
        rewrite: None,
    });
}

/// Map an editor mode to the shared type-marker subject judgment. New-task
/// modes are judged by their body; existing-target link, toggle, and
/// dependency modes accept the marker; incomplete, dependency, and picker
/// modes keep their own needs and get only the marker span.
fn type_marker_subject_for_editor(
    mode: EditorMode,
    has_close_gesture: bool,
) -> Option<super::type_marker::TypeMarkerSubject> {
    if has_close_gesture
        && matches!(mode, EditorMode::PomodoroTask | EditorMode::PomodoroLink)
    {
        return Some(super::type_marker::TypeMarkerSubject::Close);
    }
    match mode {
        EditorMode::Task
        | EditorMode::PomodoroTask
        | EditorMode::PomodoroLink
        | EditorMode::TaskToggle => None,
        EditorMode::Bullet => {
            Some(super::type_marker::TypeMarkerSubject::Bullet)
        }
        EditorMode::SubBullet => None,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            Some(super::type_marker::TypeMarkerSubject::ProjectNote)
        }
        EditorMode::Ref => {
            Some(super::type_marker::TypeMarkerSubject::Reference)
        }
        EditorMode::PomodoroNote => {
            Some(super::type_marker::TypeMarkerSubject::PomodoroNote)
        }
        EditorMode::TaskComplete => {
            Some(super::type_marker::TypeMarkerSubject::TaskComplete)
        }
        EditorMode::PomodoroSplit => {
            Some(super::type_marker::TypeMarkerSubject::Split)
        }
        EditorMode::PomodoroMerge => {
            Some(super::type_marker::TypeMarkerSubject::Merge)
        }
        EditorMode::PomodoroAdjust => {
            Some(super::type_marker::TypeMarkerSubject::Adjust)
        }
        EditorMode::PomodoroShift => {
            Some(super::type_marker::TypeMarkerSubject::Shift)
        }
        EditorMode::PomodoroClose => {
            Some(super::type_marker::TypeMarkerSubject::Close)
        }
        EditorMode::PomodoroStart => {
            Some(super::type_marker::TypeMarkerSubject::Start)
        }
        _ => None,
    }
}

/// The header token text of a list item, trimmed.
pub(super) fn list_header_text(
    item: &CaptureItem<'_>,
    list: &ListContext,
) -> String {
    item.source
        .get(list.header_start..list.header_end)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// One refusal diagnostic item for a list header block: `incomplete` with
/// the header spans and no other content, so a cursor or diagnostic on the
/// header line resolves to the list's first item. A `None` diagnostic marks
/// a still-typing incomplete state (the empty list), which needs
/// `list_item` but reports no error.
pub(super) fn list_refusal_item<'a>(
    item: &CaptureItem<'a>,
    list: &ListContext,
    diagnostic: Option<(&'static str, String)>,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    let spans = list_header_spans(item, list);
    let mut diagnostics = Vec::new();
    if let Some((code, message)) = diagnostic {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code,
            message,
            range,
            rewrite: None,
        });
    }
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: String::new(),
            mode: EditorMode::Incomplete,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: Some(list.clone()),
            spans,
            diagnostics,
            sub_bullets: Vec::new(),
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Exactly the spans a leading `@route` / `@route#section` marker gets,
/// re-lexed on the header token so the editor and execution agree.
pub(super) fn list_header_spans(
    item: &CaptureItem<'_>,
    list: &ListContext,
) -> Vec<Span> {
    let text = item
        .source
        .get(list.header_start..list.header_end)
        .unwrap_or("");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let leading = text.len() - text.trim_start().len();
    let token = Token {
        text: trimmed,
        start: list.header_start + leading,
        end: list.header_start + leading + trimmed.len(),
    };
    super::editor_classify::classify_route_token(&token)
        .map(|marker| marker.spans)
        .unwrap_or_default()
}

/// Parse one list bullet block for the editor: the same modes, spans,
/// needs, and diagnostics the execution parser reports, with an unfinished
/// ID as `incomplete` needing `block_id` plus a placeholder span and no
/// diagnostic.
pub(super) fn parse_editor_list_item<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
) -> EditorItemOutcome<'a> {
    let list = item.list.clone().expect("list bullet item");
    let header = list_header_text(item, &list);
    let file = format!("{}.md", list.route);
    let notes = list.kind == ListKind::Notes;
    let mut spans = list_header_spans(item, &list);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut needs: Vec<Need> = Vec::new();
    let error_item = |spans: Vec<Span>,
                      needs: Vec<Need>,
                      code: &'static str,
                      message: String,
                      range: Option<(usize, usize)>| {
        let mut outcome =
            list_refusal_item(item, &list, Some((code, message)), range);
        outcome.item.spans = spans;
        outcome.item.needs = needs;
        outcome
    };
    if list.ownerless {
        let line = &item.lines[0];
        let (code, message) = match classify_authored_line(line.raw) {
            AuthoredLineClass::Item(authored)
                if authored.depth == AuthoredDepth::NESTED =>
            {
                (
                    "orphaned_nested_bullet",
                    orphaned_nested_bullet_error(line.line_number),
                )
            }
            _ => (
                "invalid_child_line",
                invalid_child_line_error(line.line_number),
            ),
        };
        return error_item(
            spans.clone(),
            needs.clone(),
            code,
            message,
            Some((line.raw.start, line.raw.end)),
        );
    }
    if list.count == 0 {
        // A lone `@route` task header is a note pull (§12.20): mode
        // `note_pull` with no needs or diagnostics, keeping the route
        // spans and task-list metadata (`count: 0`) so clients can still
        // offer "start a list" from it.
        if !notes && list.section.is_none() {
            let mut outcome = list_refusal_item(
                item,
                &list,
                None,
                Some((list.header_start, list.header_end)),
            );
            outcome.item.spans = spans;
            outcome.item.needs = Vec::new();
            outcome.item.mode = EditorMode::NotePull;
            outcome.item.route = Some(list.route.clone());
            outcome.item.section = None;
            return outcome;
        }
        let mut outcome = list_refusal_item(
            item,
            &list,
            None,
            Some((list.header_start, list.header_end)),
        );
        outcome.item.spans = spans;
        outcome.item.needs = vec![Need::ListItem];
        outcome.item.route = Some(list.route.clone());
        outcome.item.section = list.section.clone();
        return outcome;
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
                return error_item(
                    spans.clone(),
                    needs.clone(),
                    "list_bullet_checkbox",
                    list_bullet_checkbox_error(status),
                    Some((parent_line.raw.start, parent_line.raw.end)),
                );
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
        return error_item(
            spans.clone(),
            needs.clone(),
            "drawer_bullet_position",
            drawer_bullet_position_list_error(notes, &example),
            Some((parent_line.raw.start, parent_line.raw.end)),
        );
    }
    let parent_tokens = tokenize_line_with_spans(&parent_line.raw);
    let parent_parse = parse_editor_line_with(
        parent_tokens,
        parent_line.raw.text,
        parent_line.raw.start,
        false,
        !notes,
        directive_occurrences,
        false,
        options.priority_level_count,
        options.task_tag_catalog(),
    );
    let mut declarations = global_declarations_from_tokens(
        parent_parse.declarations,
        parent_line.line_number,
    );
    let mut item_dependencies = ItemDependencySet::default();
    item_dependencies.absorb(&parent_parse.dependencies);
    push_relationship_needs(&mut needs, &item_dependencies);
    spans.extend(parent_parse.terminal_spans);
    spans.extend(parent_parse.dependencies.spans.iter().cloned());
    diagnostics.extend(parent_parse.diagnostics);
    // A route marker on the bullet would file it elsewhere. Its spans stay,
    // so the route picker still opens on it.
    if let Some(marker) = parent_parse.marker {
        spans.extend(marker.spans.iter().cloned());
        let range = marker.spans.first().map(|span| (span.start, span.end));
        let marker_text = parent_parse.marker_text.clone().unwrap_or_default();
        let suggestion = list_bullet_marker_suggestion(
            &marker_text,
            parent_parse.body.trim(),
            &list.route,
        );
        return error_item(
            spans.clone(),
            needs.clone(),
            "list_bullet_marker",
            list_bullet_marker_error(&header, &file, &marker_text, &suggestion),
            range,
        );
    }
    if let Some(affix) =
        list_affix_token(&parent_parse.body_tokens, item.source)
    {
        let suggestion = list_bullet_marker_suggestion(
            affix.text,
            parent_parse.body.trim(),
            &list.route,
        );
        mark_open_parent_selector(&affix, item.source, &mut spans, &mut needs);
        return error_item(
            spans.clone(),
            needs.clone(),
            "list_bullet_marker",
            list_bullet_marker_error(&header, &file, affix.text, &suggestion),
            Some((affix.start, affix.end)),
        );
    }
    // The stripped ID decides the mode: ` :id` links (pomodoro task), ` ^id`
    // names (plain task), and a section bullet never takes one.
    let (mut mode, mut block_id) = match list.kind {
        ListKind::Tasks => (EditorMode::Task, None),
        ListKind::Notes => (EditorMode::Bullet, None),
    };
    let route = Some(list.route.clone());
    let section = if notes { list.section.clone() } else { None };
    let owner_body = parent_parse.body.clone();
    let mut copied_lines = Vec::new();
    keep_copied_line(&mut copied_lines, None, parent_parse.copied);
    if let Some(stripped) = parent_parse.stripped_task_id {
        let token = stripped.token;
        match stripped.lex {
            TaskIdLex::Lone { .. } => {
                mode = EditorMode::Incomplete;
                if !needs.contains(&Need::BlockId) {
                    needs.push(Need::BlockId);
                }
                spans.push(Span {
                    start: token.start,
                    end: token.end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            TaskIdLex::Invalid { raw, .. } => {
                return error_item(
                    spans.clone(),
                    needs.clone(),
                    "invalid_project_task_id",
                    invalid_project_task_id_charset_error(&raw),
                    Some((token.start, token.end)),
                );
            }
            TaskIdLex::Valid { sigil, id } => {
                if is_reserved_project_task_id(&id) {
                    return error_item(
                        spans.clone(),
                        needs.clone(),
                        "invalid_project_task_id",
                        reserved_project_task_id_error(&id),
                        Some((token.start, token.end)),
                    );
                }
                if owner_body.trim().is_empty() {
                    return error_item(
                        spans.clone(),
                        needs.clone(),
                        "invalid_project_task_id",
                        empty_project_task_body_error(parent_line.line_number),
                        Some((token.start, token.end)),
                    );
                }
                if sigil == ':' {
                    mode = EditorMode::PomodoroTask;
                    spans.push(Span {
                        start: token.start,
                        end: token.start + 1,
                        kind: SpanKind::ProjectTaskLinkMarker,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                spans.push(Span {
                    start: token.start + 1,
                    end: token.end,
                    kind: SpanKind::ProjectTaskBlockId,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                block_id = Some(id);
            }
        }
    }
    if parent_parse.body.trim().is_empty() && block_id.is_none() {
        mode = EditorMode::Incomplete;
    }
    let mut sub_bullets = Vec::new();
    let mut req_lines: Vec<ReqLine> = Vec::new();
    // Levels count after the list shift: the bullet is the item line, so
    // only requirement chains nest past its first nested level.
    let mut level_gate = ReqLevelGate::new(REQ_LIST_FREE_LEVELS);
    for line in item.lines.iter().skip(1) {
        let line_number = line.line_number;
        let authored = match classify_authored_line(line.raw) {
            AuthoredLineClass::EmptyOrPlaceholder => {
                diagnose_empty_child_task_directives(
                    directive_occurrences,
                    line.raw.start,
                    line.raw.end,
                    line_number,
                    &mut diagnostics,
                    options.task_tag_catalog(),
                );
                if diagnostics.iter().any(|diagnostic| {
                    diagnostic.range == Some((line.raw.start, line.raw.end))
                }) {
                    continue;
                }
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
                    let req_line = ReqLine::new(
                        line_number,
                        (line.raw.start, line.raw.end),
                        line.raw.text,
                        line.raw.start,
                    );
                    level_gate
                        .push(slot.depth.level(), req_line.mark.is_some());
                    req_lines.push(req_line);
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
            AuthoredLineClass::Item(_) | AuthoredLineClass::Invalid => {
                // Only a well-formed deeper bullet learns the requirement
                // chain; malformed lines keep today's sentence.
                let deep_bullet = matches!(
                    classify_authored_line(line.raw),
                    AuthoredLineClass::Item(_)
                );
                return error_item(
                    spans.clone(),
                    needs.clone(),
                    "invalid_child_line",
                    invalid_child_line_message(
                        line_number,
                        !notes && deep_bullet,
                    ),
                    Some((line.raw.start, line.raw.end)),
                );
            }
        };
        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: line.raw.end,
        };
        let child_tokens = tokenize_line_with_spans(&child_line);
        let child_parse = parse_editor_line_with(
            child_tokens,
            child_line.text,
            child_line.start,
            false,
            !notes,
            directive_occurrences,
            true,
            options.priority_level_count,
            options.task_tag_catalog(),
        );
        declarations.extend(global_declarations_from_tokens(
            child_parse.declarations,
            line_number,
        ));
        item_dependencies.absorb(&child_parse.dependencies);
        push_relationship_needs(&mut needs, &item_dependencies);
        spans.extend(child_parse.terminal_spans);
        spans.extend(child_parse.dependencies.spans.iter().cloned());
        diagnostics.extend(child_parse.diagnostics);
        if let Some(marker) = child_parse.marker {
            spans.extend(marker.spans.iter().cloned());
            let range = marker.spans.first().map(|span| (span.start, span.end));
            let marker_text =
                child_parse.marker_text.clone().unwrap_or_default();
            let suggestion = list_bullet_marker_suggestion(
                &marker_text,
                owner_body.trim(),
                &list.route,
            );
            return error_item(
                spans.clone(),
                needs.clone(),
                "list_bullet_marker",
                list_bullet_marker_error(
                    &header,
                    &file,
                    &marker_text,
                    &suggestion,
                ),
                range,
            );
        }
        if let Some(affix) =
            list_affix_token(&child_parse.body_tokens, item.source)
        {
            let suggestion = list_bullet_marker_suggestion(
                affix.text,
                owner_body.trim(),
                &list.route,
            );
            mark_open_parent_selector(
                &affix,
                item.source,
                &mut spans,
                &mut needs,
            );
            return error_item(
                spans.clone(),
                needs.clone(),
                "list_bullet_marker",
                list_bullet_marker_error(
                    &header,
                    &file,
                    affix.text,
                    &suggestion,
                ),
                Some((affix.start, affix.end)),
            );
        }
        // A `^` on a row that says something names that row. Every other
        // token is about the bullet's own task.
        let row_id = child_parse.row_id.filter(|_| {
            child_parse.stripped_task_id.is_some()
                && super::row_ids::has_words(&child_parse.body)
        });
        if let Some(stripped) =
            child_parse.stripped_task_id.filter(|_| row_id.is_none())
        {
            let token = stripped.token;
            match stripped.lex {
                TaskIdLex::Invalid { raw, .. } => {
                    return error_item(
                        spans.clone(),
                        needs.clone(),
                        "invalid_project_task_id",
                        invalid_project_task_id_charset_error(&raw),
                        Some((token.start, token.end)),
                    );
                }
                TaskIdLex::Valid { id, .. } => {
                    if is_reserved_project_task_id(&id) {
                        return error_item(
                            spans.clone(),
                            needs.clone(),
                            "invalid_project_task_id",
                            reserved_project_task_id_error(&id),
                            Some((token.start, token.end)),
                        );
                    }
                    return error_item(
                        spans.clone(),
                        needs.clone(),
                        "misplaced_project_task_id",
                        misplaced_list_task_id_error(
                            token.text,
                            owner_body.trim(),
                        ),
                        Some((token.start, token.end)),
                    );
                }
                TaskIdLex::Lone { .. } => {
                    mode = EditorMode::Incomplete;
                    if !needs.contains(&Need::BlockId) {
                        needs.push(Need::BlockId);
                    }
                    spans.push(Span {
                        start: token.start,
                        end: token.end,
                        kind: SpanKind::InteractivePlaceholder,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
        }
        if child_parse.body.trim().is_empty() {
            // A child holding only relationship modifiers writes no bullet:
            // they belong to the item's task.
            if child_parse.dependencies.stripped_tokens == 0 {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "empty_child_after_markers",
                    message: empty_child_after_markers_error(line_number),
                    range: Some((line.raw.start, line.raw.end)),
                    rewrite: None,
                });
            }
            continue;
        }
        // The bullet line is this item's text line, so its nested lines sit
        // one level higher than their lexical depth, mirroring the execution
        // parser and the equivalence invariant.
        let depth = authored.depth.shallower();
        keep_copied_line(
            &mut copied_lines,
            Some(line.raw.start),
            child_parse.copied,
        );
        let mut body = child_parse.body;
        if let Some(row_id) = &row_id {
            super::row_ids::keep_in_body(&mut body, row_id);
        }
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
        let req_line = ReqLine::new(
            line_number,
            (line.raw.start, line.raw.end),
            authored.body,
            authored.body_start,
        );
        level_gate.push(depth.level(), req_line.mark.is_some());
        req_lines.push(req_line);
    }
    let req_host = if notes {
        ReqHost::Ineligible
    } else {
        ReqHost::NewTask
    };
    let req_markers = super::req_bullets::apply_to_editor(
        req_host,
        &owner_body,
        None,
        (parent_line.raw.start, parent_line.raw.end),
        REQ_LIST_FREE_LEVELS,
        &mut sub_bullets,
        &req_lines,
        &mut spans,
        &mut diagnostics,
    );
    // Relationships belong to the bullet's new task. A section list files
    // notes, which own none, so `bob capture` refuses them there.
    diagnostics.extend(invalid_relationship_diagnostics(&item_dependencies));
    let mut dependency_target = None;
    if !item_dependencies.is_empty() {
        if notes {
            diagnostics.push(dependency_unsupported_target_diagnostic(
                mode,
                None,
                item_dependencies.sigil(),
            ));
        } else {
            dependency_target = Some(DependencyTarget {
                kind: DependencyTargetKind::NewTask,
                route: route.clone(),
                block_id: block_id.clone(),
                inherited: false,
            });
        }
    }
    spans.sort_by_key(|span| (span.start, span.end));
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: owner_body,
            mode,
            route,
            section,
            block_id,
            needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: item_dependencies.dependency_entries(),
            blocked_tasks: item_dependencies.blocked_task_entries(),
            relations: item_dependencies.relation_entries(),
            dependency_target,
            task_complete: None,
            list: Some(list),
            spans,
            diagnostics,
            sub_bullets,
            has_local_destination: true,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers,
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines,
        },
        declarations,
    }
}

/// A trailing parent selector (`+`/`+query`) or task completion
/// (`!note:id`) among surviving body tokens: both would file the bullet
/// elsewhere, so the bullet is refused instead.
/// Interpret one move-bullet lexer hit in the editor project-note
/// post-pass, in source order. Accepted moves record an empty body, the
/// move, and the marker and block-ID spans; a `:` move also counts as a
/// link for the unused-`#pomodoro` rule and upgrades the mode. Violations
/// become diagnostics with the same codes and messages `bob capture`
/// reports. A lone sigil marks the item incomplete needing
/// `project_task_move` instead of recording anything.
#[allow(clippy::too_many_arguments)]
fn interpret_editor_move(
    hit: MoveBulletHit,
    pass: &mut ProjectTaskPass,
    sub_bullets: &mut [AuthoredSubBullet],
    spans: &mut Vec<Span>,
    needs: &mut Vec<Need>,
    mode: &mut EditorMode,
    diagnostics: &mut Vec<Diagnostic>,
    has_pending_colon_link: &mut bool,
    index: usize,
    line_number: usize,
    route: &str,
    new_id: Option<&str>,
) {
    let push_span =
        |spans: &mut Vec<Span>, start: usize, end: usize, kind: SpanKind| {
            spans.push(Span {
                start,
                end,
                kind,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        };
    match hit {
        MoveBulletHit::Invalid { code, kind, span } => {
            let message = match &kind {
                MoveBulletInvalid::Text { sigil, id } => {
                    super::move_bullet::move_bullet_text_error(
                        *sigil, id, route,
                    )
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
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                message,
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
        MoveBulletHit::Choice { span } => {
            if sub_bullets
                .get(index + 1)
                .is_some_and(|next| next.depth.is_nested())
            {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "move_choice_nested",
                    message: super::move_bullet::move_choice_nested_error(),
                    range: Some((span.start, span.end)),
                    rewrite: None,
                });
                return;
            }
            if let Some(first) = pass.register_choice(line_number) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "move_choice_duplicate",
                    message: super::move_bullet::move_choice_duplicate_error(
                        first,
                    ),
                    range: Some((span.start, span.end)),
                    rewrite: None,
                });
                return;
            }
            // A choice counts as a possible link for the unused-`#pomodoro`
            // rule, like an unfinished `- :`, but never upgrades the mode.
            *has_pending_colon_link = true;
            sub_bullets[index].body.clear();
            sub_bullets[index].move_choice =
                Some(super::model::MoveChoiceBullet {
                    range: (span.start, span.end),
                });
            push_span(
                spans,
                span.start,
                span.end,
                SpanKind::ProjectTaskMoveChoiceMarker,
            );
        }
        MoveBulletHit::Unfinished { sigil, span } => {
            *mode = EditorMode::Incomplete;
            if sigil == ':' {
                *has_pending_colon_link = true;
            }
            if !needs.contains(&Need::ProjectTaskMove) {
                needs.push(Need::ProjectTaskMove);
            }
            // The move stays visible to clients as an entry with a null
            // block ID, mirroring how complete moves report.
            sub_bullets[index].body.clear();
            sub_bullets[index].move_task = Some(MoveBullet {
                sigil,
                block_id: None,
                range: (span.start, span.end),
                via: super::model::MoveVia::Bullet,
                minted: false,
            });
            let marker = if sigil == ':' {
                SpanKind::ProjectTaskMoveLinkMarker
            } else {
                SpanKind::ProjectTaskMoveMarker
            };
            push_span(spans, span.start, span.end, marker);
            push_span(
                spans,
                span.start,
                span.end,
                SpanKind::InteractivePlaceholder,
            );
        }
        MoveBulletHit::Complete {
            sigil,
            id,
            sigil_span,
            id_span,
            ..
        } => {
            let range = (sigil_span.0, id_span.1);
            if let Some(new_id) = new_id
                && sub_bullets
                    .get(index + 1)
                    .is_some_and(|next| next.depth.is_nested())
            {
                let basename =
                    crate::native::capture_project_note::project_note_basename(
                        route, new_id,
                    );
                let stem = basename.strip_suffix(".md").unwrap_or(&basename);
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "move_bullet_nested",
                    message: super::move_bullet::move_bullet_nested_error(
                        stem, &id,
                    ),
                    range: Some(range),
                    rewrite: None,
                });
                return;
            }
            match pass.register_move(sigil, &id, line_number) {
                MoveIdOutcome::Accept => {
                    sub_bullets[index].body.clear();
                    sub_bullets[index].move_task = Some(MoveBullet {
                        sigil,
                        block_id: Some(id),
                        range,
                        via: super::model::MoveVia::Bullet,
                        minted: false,
                    });
                    let marker = if sigil == ':' {
                        SpanKind::ProjectTaskMoveLinkMarker
                    } else {
                        SpanKind::ProjectTaskMoveMarker
                    };
                    push_span(spans, sigil_span.0, sigil_span.1, marker);
                    push_span(
                        spans,
                        id_span.0,
                        id_span.1,
                        SpanKind::ProjectTaskMoveBlockId,
                    );
                }
                MoveIdOutcome::Duplicate { first_line } => {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "move_bullet_duplicate",
                        message:
                            super::move_bullet::move_bullet_duplicate_error(
                                sigil, &id, first_line,
                            ),
                        range: Some(range),
                        rewrite: None,
                    });
                }
                MoveIdOutcome::Collision { authored_line } => {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "move_bullet_id_collision",
                        message:
                            super::move_bullet::move_bullet_id_collision_error(
                                &id,
                                route,
                                line_number,
                                authored_line,
                            ),
                        range: Some(range),
                        rewrite: None,
                    });
                }
            }
        }
    }
}

/// Keep an open `+` / `+query` on a list line visible beside its
/// `list_bullet_marker` refusal: the placeholder span and `task_parent` need
/// an ordinary task's lines report, so the same picker opens on it.
fn mark_open_parent_selector(
    token: &Token<'_>,
    source: &str,
    spans: &mut Vec<Span>,
    needs: &mut Vec<Need>,
) {
    if !is_parent_task_selector_token(token, source) {
        return;
    }
    spans.push(Span {
        start: token.start,
        end: token.end,
        kind: SpanKind::InteractivePlaceholder,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    });
    if !needs.contains(&Need::TaskParent) {
        needs.push(Need::TaskParent);
    }
}

fn list_affix_token<'a>(
    tokens: &[Token<'a>],
    source: &str,
) -> Option<Token<'a>> {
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
            return Some(*token);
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
        return Some(*token);
    }
    None
}

/// Snooze teaching copy for a marker-only existing-task link, in the same
/// order `bob capture` refuses: schedule, priority, clipboard, children,
/// then the link suffixes.
fn snooze_link_conflict(
    schedule: bool,
    priority: bool,
    clip: bool,
    children: bool,
    start: bool,
    close: bool,
    named_session: bool,
) -> Option<String> {
    if schedule {
        Some(super::snooze::snooze_schedule_conflict_error())
    } else if priority {
        Some(super::snooze::snooze_priority_conflict_error())
    } else if clip {
        Some(super::snooze::snooze_existing_clip_error())
    } else if children {
        Some(super::snooze::snooze_existing_children_error())
    } else if start {
        Some(super::snooze::snooze_start_conflict_error())
    } else if close {
        Some(super::snooze::snooze_close_conflict_error())
    } else if named_session {
        Some(super::snooze::snooze_session_conflict_error())
    } else {
        None
    }
}

/// Human detail for a `%z` on an editor mode with no snoozable task target.
fn snooze_editor_unsupported_detail(mode: EditorMode) -> &'static str {
    match mode {
        EditorMode::SubBullet => {
            "a `@route+id` sub-bullet capture takes no `%z`"
        }
        EditorMode::Bullet => "a `@route#section` bullet capture takes no `%z`",
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            "a project-note capture takes no `%z`"
        }
        EditorMode::PomodoroNote => {
            "a `%n` Pomodoro-note capture takes no `%z`"
        }
        EditorMode::Ref => "a reference capture takes no `%z`",
        EditorMode::RecordNote | EditorMode::RecordUpdate => {
            "a record capture takes no `%z`"
        }
        EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate => "a notebook capture takes no `%z`",
        EditorMode::NotePull => "a note-pull capture takes no `%z`",
        EditorMode::TaskComplete => "a task completion takes no `%z`",
        EditorMode::TaskMove | EditorMode::TaskMerge => {
            "a transfer takes no `%z`"
        }
        _ => "this capture form takes no `%z`",
    }
}

pub(super) fn parse_editor_item_inner<'a>(
    item: &CaptureItem<'a>,
    options: &EditorParseOptions<'_>,
    has_clip: bool,
    has_listen: bool,
    target_run: Option<&super::item::TargetRunContext>,
    has_note: bool,
    directive_occurrences: &[super::directive::DirectiveOccurrence],
    has_sase_op: bool,
) -> EditorItemOutcome<'a> {
    // List bullets parse as their own task-bullet grammar: no whole-item
    // claims, no operator or picker forms.
    if item.list.is_some() {
        return parse_editor_list_item(item, options, directive_occurrences);
    }
    if let Some(caret_goto) = parse_editor_caret_goto_item(item) {
        return caret_goto;
    }
    if let Some(task_link) = parse_editor_task_link_item(item) {
        return task_link;
    }
    if let Some(mut task_complete) = parse_editor_task_complete_item(item) {
        if let Some(occurrence) =
            super::directive::first_task_occurrence_on_line(
                directive_occurrences,
                item.start,
                item.end,
            )
        {
            let raw = task_complete
                .item
                .task_complete
                .as_ref()
                .map(|entry| entry.raw.as_str())
                .unwrap_or("!");
            task_complete.item.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_task_complete",
                message: bang_invalid_error(
                    raw,
                    &format!(
                        "`{}`",
                        super::directive::display_token(occurrence)
                    ),
                ),
                range: Some((occurrence.span().start, occurrence.span().end)),
                rewrite: None,
            });
        }
        return task_complete;
    }
    if let Some(close) = parse_editor_close_item(item, directive_occurrences) {
        return attach_operator_dependency_rejection(close, item);
    }
    if let Some(parent_task) = parse_editor_parent_task_item(item) {
        return parent_task;
    }
    if let Some(adjustment) = parse_editor_adjust_item(item) {
        if let Some(error) = item
            .lines
            .first()
            .and_then(super::item::early_link_operator_body_diagnostic)
        {
            let mut adjustment = adjustment;
            adjustment.item.mode = EditorMode::PomodoroLink;
            adjustment.item.pomodoro_shift = None;
            adjustment.item.diagnostics = vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_link",
                message: error.message,
                range: Some(error.range),
                rewrite: None,
            }];
            return adjustment;
        }
        // Masking blanks `%s` / `%p` / `%z`, so a counted operator plus
        // extras looks exact. Those leftovers are still extra text.
        if super::directive::line_has_task_occurrence(
            directive_occurrences,
            item.start,
            item.end,
        ) && (adjustment.item.pomodoro_adjust.is_some()
            || adjustment.item.pomodoro_shift.is_some())
        {
            let (code, message) =
                if matches!(adjustment.item.mode, EditorMode::PomodoroShift) {
                    ("invalid_pomodoro_shift", POMODORO_SHIFT_SHAPE_ERROR)
                } else {
                    ("invalid_pomodoro_adjustment", POMODORO_ADJUST_SHAPE_ERROR)
                };
            let span = adjustment.item.spans.first().cloned().unwrap_or(Span {
                start: item.start,
                end: item.end,
                kind: SpanKind::PomodoroAdjust,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            return editor_operator_outcome(
                item,
                item.lines
                    .first()
                    .map(|line| line.raw.text.trim())
                    .unwrap_or(""),
                adjustment.item.mode,
                span,
                code,
                message,
                Some((item.start, item.end)),
            );
        }
        return attach_operator_dependency_rejection(adjustment, item);
    }
    if !has_clip
        && !directive_occurrences
            .iter()
            .any(super::directive::is_task_occurrence)
    {
        if let Some(reference) =
            parse_editor_ref_item(item, options, has_listen)
        {
            return reference;
        }
        if has_listen {
            // `%l` on a non-reference shape falls through to the generic
            // task path; `apply_listen_directive` reports it.
        }
    }
    // A narrow `@route:id!` item drops that task's active snooze row. It is
    // claimed before ordinary marker classification so the trailing `!`
    // never reaches block-ID validation. The already-validated route,
    // block ID, and source range name the link directly: re-parsing the
    // masked `@route:id` prefix through ordinary marker classification
    // treats an unescaped all-numeric route as prose, while strict
    // execution drops it. Numeric prose keeps its meaning everywhere else;
    // only this narrow claimed drop uses the validated parts.
    if target_run.is_none()
        && !directive_occurrences
            .iter()
            .any(super::directive::is_task_occurrence)
        && let Some((
            drop_route,
            drop_block_id,
            (drop_start, drop_end),
            marker_text,
        )) = super::item::parse_snooze_drop_item(item)
    {
        let route_end = drop_start + 1 + drop_route.len();
        let block_start = route_end + 1;
        let block_end = drop_end - 1;
        debug_assert_eq!(block_start + drop_block_id.len(), block_end);
        debug_assert_eq!(
            item.source.get(drop_start..drop_end),
            Some(marker_text.as_str())
        );
        let link_text = marker_text
            .strip_suffix('!')
            .unwrap_or(marker_text.as_str())
            .to_string();
        let mut spans = vec![
            Span {
                start: drop_start,
                end: route_end,
                kind: SpanKind::PomodoroRoute,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            },
            Span {
                start: block_start,
                end: block_end,
                kind: SpanKind::PomodoroBlockId,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            },
            Span {
                start: drop_end - 1,
                end: drop_end,
                kind: SpanKind::Snooze,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            },
        ];
        spans.sort_by_key(|span| (span.start, span.end));
        let local_marker = LocalDestinationMarker {
            start: drop_start,
            end: block_end,
            text: link_text.clone(),
            mode: EditorMode::PomodoroLink,
            route: Some(drop_route.clone()),
            block_id: Some(drop_block_id.clone()),
            section: None,
        };
        return EditorItemOutcome {
            item: EditorItemParse {
                index: item.index,
                start: item.start,
                end: item.end,
                line_start: item.line_start,
                line_end: item.line_end,
                body: String::new(),
                mode: EditorMode::PomodoroLink,
                route: Some(drop_route),
                section: None,
                block_id: Some(drop_block_id),
                needs: Vec::new(),
                ref_listen: false,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: None,
                pomodoro_merge: None,
                pomodoro_close: None,
                pomodoro_past: None,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                task_complete: None,
                list: None,
                spans,
                diagnostics: Vec::new(),
                sub_bullets: Vec::new(),
                has_local_destination: true,
                local_destination_markers: vec![local_marker],
                drawer_bullet_target: None,
                targets: Vec::new(),
                merge_in: None,
                req_markers: Vec::new(),
                has_clip: false,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                copied_lines: Vec::new(),
            },
            declarations: Vec::new(),
        };
    }
    let mut spans: Vec<Span> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut seen = SeenMarkers::default();
    seen.clip = has_clip;
    let mut declarations = Vec::new();
    let mut local_destination_marker = None;
    let mut local_destination_markers = Vec::new();

    let parent_item_line = item.lines.first().expect("nonempty item");
    let parent_line = parent_item_line.raw;
    let parent_tokens = tokenize_line_with_spans(&parent_line);
    let mut parent_parse = parse_editor_line_with(
        parent_tokens,
        parent_line.text,
        parent_line.start,
        true,
        false,
        directive_occurrences,
        false,
        options.priority_level_count,
        options.task_tag_catalog(),
    );
    extend_target_run_terminal_spans(
        &mut parent_parse.terminal_spans,
        target_run,
        parent_item_line.line_number,
    );
    declarations.extend(global_declarations_from_tokens(
        parent_parse.declarations,
        parent_item_line.line_number,
    ));
    seen.absorb_terminal_spans(
        &parent_parse.terminal_spans,
        item.source,
        &mut diagnostics,
    );
    spans.extend(parent_parse.terminal_spans);
    diagnostics.extend(parent_parse.diagnostics);

    // Every `&note:block-id` modifier on this item, across its parent and
    // authored-child lines. Ownership (`dependency_target`), incomplete
    // needs, and mode rejections resolve once the item's marker is known.
    let mut item_dependencies = ItemDependencySet::default();
    item_dependencies.absorb(&parent_parse.dependencies);
    // The same modifiers line by line, for the rows of a new project.
    let mut relationship_lines: Vec<LineRelationships> = Vec::new();
    relationship_lines.extend(LineRelationships::from_line(
        parent_line.start,
        None,
        &parent_parse.dependencies,
    ));

    let caret = classify_caret_item(item, parent_line, has_clip);

    let mut body = parent_parse.body;
    let mut copied_lines = Vec::new();
    keep_copied_line(&mut copied_lines, None, parent_parse.copied);
    let mut has_local_destination = parent_parse.has_destination_marker;
    if local_destination_marker.is_none() {
        local_destination_marker = parent_parse.marker_text.clone();
    }
    let mut own_local_destination_marker_index = None;
    if let Some(marker) = complete_local_destination_marker(
        parent_parse.marker_text.as_deref(),
        parent_parse.marker.as_ref(),
    ) {
        local_destination_markers.push(marker);
        own_local_destination_marker_index =
            Some(local_destination_markers.len() - 1);
    }
    // Set only when the parent's marker is a complete sub-bullet marker whose
    // trailing name only passed the wider Pomodoro charset -- i.e. it needs a
    // strict re-check once we know whether this item is a task toggle.
    let mut sub_bullet_relaxed_section_range = None;
    let (
        mut mode,
        mut route,
        mut section,
        mut block_id,
        mut needs,
        mut pomodoro_start,
        mut pomodoro_close,
    ) = match &parent_parse.marker {
        Some(marker) => {
            spans.extend(marker.spans.clone());
            seen.absorb_route(None, &mut diagnostics);
            if marker.mode == EditorMode::SubBullet
                && marker.section.as_deref().is_some_and(|section| {
                    !section.is_empty() && !is_valid_drawer_section(section)
                })
            {
                let start = marker.spans.first().map(|span| span.start);
                let end = marker.spans.last().map(|span| span.end);
                if let (Some(start), Some(end)) = (start, end) {
                    sub_bullet_relaxed_section_range = Some((start, end));
                }
            }
            (
                marker.mode,
                marker.route.clone(),
                marker.section.clone(),
                marker.block_id.clone(),
                marker.needs.clone(),
                marker.pomodoro_start.clone(),
                marker.pomodoro_close.clone(),
            )
        }
        None => (EditorMode::Task, None, None, None, Vec::new(), None, None),
    };

    // Project-note task bullets take the list ID rule: the ID may sit
    // anywhere in the trailing marker run, so it leaves before marker
    // extraction and schedule/priority markers behind it still resolve.
    // The project-note marker may sit on a child line: a sealed marker
    // there routes the whole item, so every sibling takes the ID rule.
    // Deeper children count only where the loop below admits them.
    let child_seals_note = super::req_bullets::admitted_authored_lines(item)
        .iter()
        .flatten()
        .any(|admitted| child_line_seals_project_note(admitted.authored.body));
    let parent_takes_ids = matches!(
        mode,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
    ) || child_seals_note;
    let mut sub_bullets = Vec::new();
    let mut child_task_tokens: Vec<Option<Token<'_>>> = Vec::new();
    let mut child_task_stripped: Vec<Option<StrippedTaskId<'_>>> = Vec::new();
    let mut child_task_lines: Vec<usize> = Vec::new();
    let mut child_move_hits: Vec<Option<MoveBulletHit>> = Vec::new();
    let mut req_lines: Vec<ReqLine> = Vec::new();
    let mut has_first_level_owner = false;
    let mut level_gate = ReqLevelGate::new(REQ_FREE_LEVELS);
    for line in item.lines.iter().skip(1) {
        let line_number = line.line_number;
        let raw = line.raw;
        // The item's mode is final only after every child line, so deeper
        // lines pass a lexical gate here and the host-aware resolver
        // re-checks them below. Refusal copy reads the mode known so far.
        // A `%n` item becomes a Pomodoro note after this parse.
        let nests_reqs = !has_note
            && ReqHost::from_mode(mode, &body, section.as_deref()).nests_reqs();
        let authored = match classify_authored_line(raw) {
            AuthoredLineClass::EmptyOrPlaceholder => {
                let before = diagnostics.len();
                diagnose_empty_child_task_directives(
                    directive_occurrences,
                    raw.start,
                    raw.end,
                    line_number,
                    &mut diagnostics,
                    options.task_tag_catalog(),
                );
                if diagnostics.len() > before {
                    continue;
                }
                if let Some(depth) =
                    super::clip_placement::placeholder_bullet_depth(raw.text)
                    && let Some(slot) = super::clip_placement::slot_bullet(
                        depth,
                        directive_occurrences,
                        line_number,
                        raw.start,
                        raw.end,
                        sub_bullets.len() + 1,
                    )
                {
                    if depth.is_nested() && !has_first_level_owner {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "orphaned_nested_bullet",
                            message: orphaned_nested_bullet_error(line_number),
                            range: Some((raw.start, raw.end)),
                            rewrite: None,
                        });
                        continue;
                    }
                    child_task_tokens.push(None);
                    child_task_stripped.push(None);
                    child_task_lines.push(line_number);
                    child_move_hits.push(None);
                    let req_line = ReqLine::new(
                        line_number,
                        (raw.start, raw.end),
                        raw.text,
                        raw.start,
                    );
                    level_gate.push(depth.level(), req_line.mark.is_some());
                    req_lines.push(req_line);
                    sub_bullets.push(slot);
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
                if nests_reqs && is_deep_placeholder_row(raw.text) =>
            {
                continue;
            }
            AuthoredLineClass::Item(_) | AuthoredLineClass::Invalid => {
                // Only a well-formed deeper bullet learns the requirement
                // chain; malformed lines keep today's sentence.
                let deep_bullet = matches!(
                    classify_authored_line(raw),
                    AuthoredLineClass::Item(_)
                );
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_child_line",
                    message: invalid_child_line_message(
                        line_number,
                        nests_reqs && deep_bullet,
                    ),
                    range: Some((raw.start, raw.end)),
                    rewrite: None,
                });
                continue;
            }
        };
        if authored.depth.is_nested() && !has_first_level_owner {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "orphaned_nested_bullet",
                message: orphaned_nested_bullet_error(line_number),
                range: Some((raw.start, raw.end)),
                rewrite: None,
            });
            continue;
        }

        let child_line = RawLine {
            text: authored.body,
            start: authored.body_start,
            end: raw.end,
        };
        let child_tokens = tokenize_line_with_spans(&child_line);
        let mut child_parse = parse_editor_line_with(
            child_tokens,
            child_line.text,
            child_line.start,
            false,
            parent_takes_ids,
            directive_occurrences,
            true,
            options.priority_level_count,
            options.task_tag_catalog(),
        );
        extend_target_run_terminal_spans(
            &mut child_parse.terminal_spans,
            target_run,
            line_number,
        );
        item_dependencies.absorb(&child_parse.dependencies);
        relationship_lines.extend(LineRelationships::from_line(
            raw.start,
            Some(authored.depth),
            &child_parse.dependencies,
        ));
        declarations.extend(global_declarations_from_tokens(
            child_parse.declarations,
            line_number,
        ));

        seen.absorb_terminal_spans(
            &child_parse.terminal_spans,
            item.source,
            &mut diagnostics,
        );
        spans.extend(child_parse.terminal_spans);
        diagnostics.extend(child_parse.diagnostics);

        if child_parse.has_destination_marker {
            has_local_destination = true;
            if local_destination_marker.is_none() {
                local_destination_marker = child_parse.marker_text.clone();
            }
        }
        if let Some(marker) = complete_local_destination_marker(
            child_parse.marker_text.as_deref(),
            child_parse.marker.as_ref(),
        ) {
            local_destination_markers.push(marker);
        }
        if let Some(marker) = &child_parse.marker {
            spans.extend(marker.spans.clone());
            let range = marker.spans.first().map(|span| (span.start, span.end));
            if seen.absorb_route(range, &mut diagnostics) {
                mode = marker.mode;
                route = marker.route.clone();
                section = marker.section.clone();
                block_id = marker.block_id.clone();
                needs = marker.needs.clone();
                pomodoro_start = marker.pomodoro_start.clone();
                pomodoro_close = marker.pomodoro_close.clone();
            }
        }

        let drawer_hit = authored
            .depth
            .is_first()
            .then(|| {
                super::drawer_bullet::scan_leading(
                    authored.body,
                    authored.body_start,
                )
            })
            .flatten();
        // Move bullets claim the line from its raw shape before the
        // trailing-ID rule runs; the project-note post-pass interprets
        // the hit and the line never reaches the new-task path.
        let move_hit = super::item::overlay_task_directives_on_move(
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
            raw.start,
            raw.end,
        );
        if let Some(super::drawer_bullet::DrawerBulletHit::Complete {
            leftover,
            ..
        }) = drawer_hit.as_ref()
            && !leftover.is_empty()
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "drawer_bullet_text",
                message: super::drawer_bullet::drawer_bullet_text_error(),
                range: Some((raw.start, raw.end)),
                rewrite: None,
            });
        }
        if let Some(super::drawer_bullet::DrawerBulletHit::Invalid {
            span,
            raw: token,
        }) = drawer_hit.as_ref()
        {
            let message = if token.starts_with('"')
                || token.starts_with('“')
                || !token.starts_with('#')
            {
                super::drawer_bullet::invalid_quoted_drawer_error(token)
            } else {
                INVALID_DRAWER_ERROR.to_string()
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_drawer",
                message,
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }

        // A stripped task ID defers to the project-note post-pass, which
        // reports the ID refusal with the execution code.
        let id_pending = child_parse.stripped_task_id.is_some();
        if child_parse.body.is_empty() && drawer_hit.is_none() && !id_pending {
            // A child holding only dependency modifiers contributes no
            // empty bullet: its prerequisites belong to the item's
            // dependent. Any other emptied child stays an error.
            if child_parse.dependencies.stripped_tokens == 0 {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "empty_child_after_markers",
                    message: empty_child_after_markers_error(line_number),
                    range: Some((raw.start, raw.end)),
                    rewrite: None,
                });
            }
        } else if matches!(
            drawer_hit,
            Some(super::drawer_bullet::DrawerBulletHit::Incomplete { .. })
                | Some(super::drawer_bullet::DrawerBulletHit::Invalid { .. })
        ) {
            if authored.depth.is_first() {
                has_first_level_owner = true;
            }
        } else {
            child_task_tokens.push(child_parse.body_tokens.last().copied());
            child_task_stripped.push(child_parse.stripped_task_id.clone());
            child_task_lines.push(line_number);
            child_move_hits.push(move_hit);
            let mut copied = child_parse.copied;
            let (child_body, drawer) = match drawer_hit {
                Some(super::drawer_bullet::DrawerBulletHit::Escaped {
                    ..
                }) => {
                    let body = super::drawer_bullet::unescape_escaped_body(
                        &child_parse.body,
                    );
                    copied = without_front(
                        &copied,
                        child_parse.body.len() - body.len(),
                    );
                    (body, None)
                }
                Some(super::drawer_bullet::DrawerBulletHit::Complete {
                    selector,
                    title,
                    ..
                }) => (title, Some(selector)),
                _ => (child_parse.body, None),
            };
            // A stripped task ID defers to the project-note post-pass
            // without a diagnostic; everything else keeps the empty-child
            // refusal and stays out of the bullet list.
            let empty_bullet = child_body.is_empty() && drawer.is_none();
            if empty_bullet
                && !id_pending
                && child_parse.dependencies.stripped_tokens == 0
            {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "empty_child_after_markers",
                    message: empty_child_after_markers_error(line_number),
                    range: Some((raw.start, raw.end)),
                    rewrite: None,
                });
            }
            if !empty_bullet || id_pending {
                keep_copied_line(&mut copied_lines, Some(raw.start), copied);
                sub_bullets.push(super::clip_placement::with_line_clip(
                    AuthoredSubBullet {
                        body: child_body,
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
                        row_id: child_parse
                            .row_id
                            .filter(|_| !parent_takes_ids),
                    },
                    directive_occurrences,
                    line_number,
                    raw.start,
                    raw.end,
                    sub_bullets.len() + 1,
                ));
                let req_line = ReqLine::new(
                    line_number,
                    (raw.start, raw.end),
                    authored.body,
                    authored.body_start,
                );
                level_gate
                    .push(authored.depth.level(), req_line.mark.is_some());
                req_lines.push(req_line);
                if authored.depth.is_first() {
                    has_first_level_owner = true;
                }
            }
        }
    }

    // A marker-only `@route+block-id` with no body, authored children, or
    // other item-wide markers is Ensure Next. A glued `#drawer` suffix
    // always stays a drawer capture and never toggles.
    let has_drawer = section.is_some();
    let toggle_eligible = body.is_empty()
        && sub_bullets.is_empty()
        && !seen.schedule
        && !seen.priority
        && !seen.clip
        && !has_drawer;
    let has_explicit_toggle = spans
        .iter()
        .any(|span| span.kind == SpanKind::TaskToggleExplicitToggle);
    if has_explicit_toggle && !toggle_eligible {
        let range = spans.iter().find_map(|span| {
            (span.kind == SpanKind::TaskToggleExplicitToggle)
                .then_some((span.start, span.end))
        });
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "unsupported_explicit_toggle",
            message: EXPLICIT_TOGGLE_ONLY_MARKER_ERROR.to_string(),
            range,
            rewrite: None,
        });
    }
    let is_task_tag_span =
        |kind| matches!(kind, SpanKind::TaskTag | SpanKind::TaskTagSigil);
    let parent_has_task_tag = spans.iter().any(|span| {
        span.kind == SpanKind::TaskTag
            && parent_line.start <= span.start
            && span.end <= parent_line.end
    });
    let task_tags_on_parent_only = spans
        .iter()
        .filter(|span| is_task_tag_span(span.kind))
        .all(|span| {
            parent_line.start <= span.start && span.end <= parent_line.end
        });
    let task_tags_only = !seen.task_tags.is_empty()
        && parent_has_task_tag
        && task_tags_on_parent_only
        && !seen.fresh
        && !seen.snooze
        && !seen.type_marker
        && !has_note
        && item_dependencies.is_empty()
        && !has_explicit_toggle
        && !spans.iter().any(|span| {
            matches!(
                span.kind,
                SpanKind::Schedule | SpanKind::Priority | SpanKind::Directive
            )
        });
    let sigil_without_valid_name = spans
        .iter()
        .filter(|span| span.kind == SpanKind::TaskTagSigil)
        .any(|span| {
            !spans.iter().any(|tag| {
                tag.kind == SpanKind::TaskTag && span.end == tag.start
            })
        });
    let mut parent_tag_names = Vec::new();
    let mut sase_sigils_complete = !sigil_without_valid_name;
    for occ in directive_occurrences {
        let span = occ.span();
        if parent_line.start <= span.start && span.end <= parent_line.end {
            if let super::directive::DirectiveOccurrence::Complete {
                kind: super::directive::DirectiveKind::TaskTag { name, .. },
                ..
            } = occ
            {
                match name {
                    Some(tag_name) => parent_tag_names.push(tag_name.as_str()),
                    None => sase_sigils_complete = false,
                }
            } else if matches!(
                occ,
                super::directive::DirectiveOccurrence::Invalid { code, .. }
                    if !super::directive::task_tag_spans(occ).is_empty()
                        || *code == super::directive::INCOMPLETE_TASK_TAG_CODE
            ) {
                sase_sigils_complete = false;
            }
        } else if !super::directive::task_tag_spans(occ).is_empty() {
            sase_sigils_complete = false;
        }
    }
    // Judged without the children: empty placeholder rows drop out only
    // once requirements are read, below.
    let sase_marker_only = has_sase_op
        && sase_sigils_complete
        && !seen.fresh
        && !seen.snooze
        && !seen.type_marker
        && !has_note
        && item_dependencies.is_empty()
        && !has_explicit_toggle
        && !spans.iter().any(|span| {
            matches!(
                span.kind,
                SpanKind::Schedule
                    | SpanKind::Priority
                    | SpanKind::Directive
                    | SpanKind::PomodoroStart
                    | SpanKind::PomodoroClose
                    | SpanKind::Drawer
            )
        })
        && super::sase_block::existing_target_sase_eligible(
            route.is_some(),
            block_id.is_some(),
            true,
            !has_drawer,
            body.is_empty(),
            true,
            !seen.schedule && !seen.priority && !seen.clip,
            &parent_tag_names,
        );
    let toggle_eligible = toggle_eligible && !has_sase_op;
    if sase_marker_only
        && sub_bullets.is_empty()
        && mode == EditorMode::SubBullet
    {
        mode = EditorMode::TaskSaseBlock;
        rekind_sub_bullet_spans(&mut spans);
        if let Some(index) = own_local_destination_marker_index {
            local_destination_markers[index].mode = EditorMode::TaskSaseBlock;
        }
    } else if toggle_eligible && mode == EditorMode::SubBullet && task_tags_only
    {
        mode = EditorMode::TaskTag;
        rekind_sub_bullet_spans(&mut spans);
        if let Some(index) = own_local_destination_marker_index {
            local_destination_markers[index].mode = EditorMode::TaskTag;
        }
    } else if toggle_eligible && mode == EditorMode::SubBullet {
        mode = EditorMode::TaskToggle;
        rekind_sub_bullet_spans(&mut spans);
        if let Some(index) = own_local_destination_marker_index {
            local_destination_markers[index].mode = EditorMode::TaskToggle;
        }
    } else if mode == EditorMode::SubBullet
        && has_drawer
        && body.trim().is_empty()
        && sub_bullet_relaxed_section_range.is_none()
    {
        // A glued drawer capture with no parent note text needs its note
        // text, unless first-level bullets already supply the notes: each
        // one becomes its own note inside the drawer. Clipboard notes
        // supply the notes the same way.
        let has_first_level_note =
            sub_bullets.iter().any(|bullet| bullet.depth.is_first())
                || seen.clip;
        if has_first_level_note {
            needs.retain(|need| *need != Need::DrawerText);
        } else {
            if !needs.contains(&Need::DrawerText) {
                needs.push(Need::DrawerText);
            }
            if mode != EditorMode::Incomplete {
                // Keep SubBullet mode but mark incomplete via needs; the
                // editor shows the drawer menu and the missing-text hint.
                // Diagnostics stay empty so the menu can open.
            }
        }
    } else if let Some(range) = sub_bullet_relaxed_section_range {
        mode = EditorMode::Task;
        route = None;
        section = None;
        block_id = None;
        needs = Vec::new();
        spans.retain(|span| {
            !matches!(
                span.kind,
                SpanKind::SubBulletRoute
                    | SpanKind::SubBulletBlockId
                    | SpanKind::Drawer
            )
        });
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "invalid_drawer",
            message: INVALID_DRAWER_ERROR.to_string(),
            range: Some(range),
            rewrite: None,
        });
        local_destination_marker = None;
        if let Some(index) = own_local_destination_marker_index {
            local_destination_markers.remove(index);
        }
    }

    // A recognized `z:` rides the editor parse as a `snooze` span. The
    // strict path refuses every snooze incompatibility with one
    // `invalid_snooze` teaching message, so the editor reports the same
    // message here instead of the link/close conflicts below. Bare `z:`
    // already reported `incomplete_snooze` at the line level.
    let snooze_span = spans
        .iter()
        .find(|span| span.kind == SpanKind::Snooze)
        .map(|span| (span.start, span.end));
    let snooze_bare = snooze_span.is_some_and(|(start, end)| {
        item.source.get(start..end).is_some_and(|text| text == "z:")
    });
    let snooze_active = seen.snooze && !snooze_bare;
    // A fanned target run owns its snooze diagnostic at the combine step:
    // per-member parses stay quiet so the multi-target refusal below is
    // the single failure, exactly like `bob capture`.
    let fanned_run_snooze =
        target_run.is_some_and(|run| run.terminal_markers.snooze.is_some());
    // A solo `@route:block-id…` item links an existing task instead of
    // creating one, so `capture-parse` reports `pomodoro_link` exactly like
    // `bob capture` executes it. Anything else on the item (authored
    // children, clipboard, schedule, or priority markers) is an
    // `invalid_pomodoro_link` conflict instead of a new task. A close
    // suffix's schedule/priority conflicts report `invalid_pomodoro_close`
    // below with the conflicting marker's range instead. With a `z:` the
    // snooze gate below reports `invalid_snooze` with the same message
    // `bob capture` refuses with.
    if mode == EditorMode::PomodoroTask
        && body.is_empty()
        && parent_parse
            .marker
            .as_ref()
            .is_some_and(|marker| marker.mode == EditorMode::PomodoroTask)
    {
        mode = EditorMode::PomodoroLink;
        if let Some(index) = own_local_destination_marker_index {
            local_destination_markers[index].mode = EditorMode::PomodoroLink;
        }
        let range = parent_parse.marker.as_ref().and_then(|marker| {
            let start = marker.spans.first().map(|span| span.start)?;
            let end = marker.spans.last().map(|span| span.end)?;
            Some((start, end))
        });
        let close_defers_schedule =
            pomodoro_close.is_some() && (seen.schedule || seen.priority);
        // Bare `z:` already reported `incomplete_snooze` at the line
        // level; that first failure wins, exactly like `bob capture`.
        // Bare `z:` already reported `incomplete_snooze` at the line
        // level; that first failure wins, exactly like `bob capture`, so
        // neither the snooze nor the link conflict runs for it.
        let link_snooze = !snooze_bare && snooze_active && !fanned_run_snooze;
        if link_snooze {
            if let Some(message) = snooze_link_conflict(
                seen.schedule,
                seen.priority,
                seen.clip,
                !sub_bullets.is_empty(),
                pomodoro_start.is_some(),
                pomodoro_close.is_some(),
                section.is_some(),
            ) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: super::snooze::INVALID_SNOOZE_CODE,
                    message,
                    range: snooze_span.or(range),
                    rewrite: None,
                });
            }
        } else if !snooze_bare {
            let conflict = if item_dependencies.has_entries() {
                // Relationship extras use `relationship_needs_text`.
                None
            } else if !sub_bullets.is_empty() && pomodoro_close.is_some() {
                Some(POMODORO_LINK_CHILD_CONFLICT_ERROR)
            } else if seen.schedule && !close_defers_schedule {
                Some(POMODORO_LINK_SCHEDULE_CONFLICT_ERROR)
            } else if seen.priority && !close_defers_schedule {
                Some(POMODORO_LINK_PRIORITY_CONFLICT_ERROR)
            } else if seen.clip && pomodoro_close.is_some() {
                Some(POMODORO_LINK_CLIP_CONFLICT_ERROR)
            } else {
                None
            };
            if let Some(message) = conflict {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_link",
                    message: message.to_string(),
                    range,
                    rewrite: None,
                });
            }
        }
    }

    // A task body made entirely of session operators after a link start is
    // almost always a spaced timing spelling. Keep it editable as a link
    // item, but point the diagnostic at those operators and teach the glued
    // `+` spelling when it is unambiguous.
    if mode == EditorMode::PomodoroTask
        && let Some(marker_text) = parent_parse.marker_text.as_deref()
        && let Some(error) = super::item::pomodoro_link_operator_body_diagnostic(
            parent_line.text,
            marker_text,
            &parent_parse.body_tokens,
        )
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "invalid_pomodoro_link",
            message: error.message,
            range: Some(error.range),
            rewrite: None,
        });
    }

    // A `=x` close suffix cannot combine with `s:<N>`, `$<N>`, or `%c`:
    // report `invalid_pomodoro_close` on the conflicting marker itself,
    // mirroring `bob capture`'s strict execution errors. Applies to both
    // solo links and body-bearing task captures. With a `z:` the snooze
    // gate below reports `invalid_snooze` with the same message `bob
    // capture` refuses with.
    if pomodoro_close.is_some()
        && (mode == EditorMode::PomodoroTask
            || mode == EditorMode::PomodoroLink)
        && !snooze_bare
    {
        if seen.schedule
            && !snooze_active
            && let Some(span) =
                spans.iter().find(|span| span.kind == SpanKind::Schedule)
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_close",
                message: POMODORO_CLOSE_SCHEDULE_CONFLICT_ERROR.to_string(),
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
        if seen.priority
            && !snooze_active
            && let Some(span) =
                spans.iter().find(|span| span.kind == SpanKind::Priority)
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_close",
                message: POMODORO_CLOSE_PRIORITY_CONFLICT_ERROR.to_string(),
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
        if seen.clip
            && !snooze_active
            && let Some(span) =
                spans.iter().find(|span| span.kind == SpanKind::Directive)
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_close",
                message: POMODORO_LINK_CLIP_CONFLICT_ERROR.to_string(),
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
    }

    // Snooze incompatibilities for non-link modes are reported after the
    // caret section below, which may still re-mode the item: see the
    // consolidated snooze gate there.

    // Project task IDs (` :id` / ` ^id`) and move bullets (`- ^<id>` /
    // `- :<id>`) are a post-pass over the parsed lines, mirroring
    // execution's evaluation order through the shared `ProjectTaskPass`:
    // the parent line, then each child in source order, then the
    // unused-`#pomodoro` rule. Accepted IDs are stripped from the
    // sub-bullet bodies and recorded on them; accepted moves are recorded
    // with empty bodies and their own spans; violations become
    // diagnostics. A lone trailing sigil is an unfinished ID: `incomplete`
    // needing `block_id` with a placeholder span over the sigil and no
    // diagnostic. A lone move sigil is an unfinished move: `incomplete`
    // needing `project_task_move` with marker and placeholder spans over
    // the sigil and no diagnostic. A project note with at least one
    // accepted ` :` task or `:` move upgrades to `pomodoro_project_note`.
    //
    // Both sealed forms run this pass so `bob capture` and `capture-parse`
    // agree on every rule. The entry mode tells the create form from the
    // offer form for the unused-`#pomodoro` diagnostic, which execution
    // only reports for the create form.
    let is_create_note = mode == EditorMode::ProjectNote;
    // Kept apart from the mode, which an unfinished ID or move turns
    // `Incomplete` while the item is still a sealed project.
    let sealed_project =
        is_create_note || mode == EditorMode::PomodoroProjectNote;
    if sealed_project {
        let mut pass = ProjectTaskPass::new();
        let mut has_pending_colon_link = false;
        if let Some(message) = pass.check_parent(&body) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "misplaced_project_task_id",
                message,
                range: parent_parse
                    .body_tokens
                    .last()
                    .map(|token| (token.start, token.end)),
                rewrite: None,
            });
        }
        let route_name = route.as_deref().unwrap_or_default();
        let new_id = block_id.as_deref();
        for index in 0..sub_bullets.len() {
            let token = child_task_tokens[index];
            let stripped = child_task_stripped.get(index).cloned().flatten();
            let line_number = child_task_lines[index];
            // The stripped token carries the span; it left the body before
            // marker extraction, so the body below is already clean.
            let token =
                stripped.as_ref().map(|stripped| stripped.token).or(token);
            // A claimed move bullet never reaches the new-task path: its
            // hit decides spans, needs, and diagnostics here. Without a
            // parent route the move cannot name its source, so the line
            // keeps the trailing-ID path exactly as before.
            if route.is_some()
                && let Some(hit) = child_move_hits[index].clone()
            {
                interpret_editor_move(
                    hit,
                    &mut pass,
                    &mut sub_bullets,
                    &mut spans,
                    &mut needs,
                    &mut mode,
                    &mut diagnostics,
                    &mut has_pending_colon_link,
                    index,
                    line_number,
                    route_name,
                    new_id,
                );
                continue;
            }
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
                    mode = EditorMode::Incomplete;
                    if sigil == ':' {
                        has_pending_colon_link = true;
                    }
                    if !needs.contains(&Need::BlockId) {
                        needs.push(Need::BlockId);
                    }
                    if let Some(token) = token {
                        spans.push(Span {
                            start: token.start,
                            end: token.end,
                            kind: SpanKind::InteractivePlaceholder,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                }
                ChildTaskOutcome::Accept { sigil, id } => {
                    if let Some(move_line) = pass.move_line_for(&id) {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "move_bullet_id_collision",
                            message:
                                super::move_bullet::move_bullet_id_collision_error(
                                    &id,
                                    route_name,
                                    move_line,
                                    line_number,
                                ),
                            range: token
                                .map(|token| (token.start, token.end)),
                            rewrite: None,
                        });
                        continue;
                    }
                    let link = sigil == ':';
                    sub_bullets[index].task_id =
                        Some(ProjectTaskId { block_id: id, link });
                    if let Some(token) = token {
                        if link {
                            spans.push(Span {
                                start: token.start,
                                end: token.start + 1,
                                kind: SpanKind::ProjectTaskLinkMarker,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                        spans.push(Span {
                            start: token.start + 1,
                            end: token.end,
                            kind: SpanKind::ProjectTaskBlockId,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                }
                ChildTaskOutcome::Error { code, message } => {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code,
                        message,
                        range: token.map(|token| (token.start, token.end)),
                        rewrite: None,
                    });
                }
            }
        }
        // A `#pomodoro` name picks the Pomodoro that ` :<id>` Task Links
        // go under. The diagnostic covers the `#name` component. An
        // unfinished ` :` ID or pending `- :` move counts as a link (a
        // lone `^` does not, per Rule 7). Only the create form reports it
        // at parse time; the offer form resolves offers during planning.
        if is_create_note
            && section.is_some()
            && !pass.has_link
            && !has_pending_colon_link
        {
            let range = spans
                .iter()
                .find(|span| span.kind == SpanKind::PomodoroName)
                .map(|span| (span.start.saturating_sub(1), span.end));
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "unused_project_note_pomodoro",
                message: unused_project_note_pomodoro_error(
                    section.as_deref().unwrap_or_default(),
                ),
                range,
                rewrite: None,
            });
        }
        if pass.has_link && mode == EditorMode::ProjectNote {
            mode = EditorMode::PomodoroProjectNote;
        }
    }

    // A leading `^` token claims its item (see `classify_caret_item`):
    // complete shapes report `pomodoro_link` with the `active_task_*`
    // spans, partial shapes report `incomplete`, and near misses report
    // `pomodoro_link` with an `invalid_pomodoro_link` diagnostic. The `^`
    // token replaces any ordinary marker the generic pass resolved, and a
    // `@@` declaration never applies to the item.
    let has_caret_item = caret.is_some();
    // A caret shape that already diagnosed itself (near miss or malformed
    // selection) owns the item's failure: the snooze gate below stays
    // quiet so `bob capture` and `capture-parse` report the same single
    // error.
    let mut caret_diagnosed = false;
    if let Some(caret) = caret {
        local_destination_markers.clear();
        local_destination_marker = None;
        has_local_destination = true;
        let token_start = caret.token.start;
        let token_end = caret.token.end;
        match caret.kind {
            CaretItemKind::Complete {
                route: caret_route,
                block_id: caret_block,
                pomodoro_name: caret_name,
                start: caret_start,
                close: caret_close,
                link_end,
                name_range,
                start_offset,
                bare_name: _,
                start_ranges,
                close_in_progress,
                close_park,
                close_complete,
                close_drop,
                conflict,
            } => {
                mode = EditorMode::PomodoroLink;
                body = if caret.solo_parent {
                    String::new()
                } else {
                    body
                };
                let route_end = token_start + 1 + caret_route.len();
                route = Some(caret_route);
                section = caret_name;
                block_id = Some(caret_block);
                needs = Vec::new();
                pomodoro_start = caret_start;
                pomodoro_close = caret_close;
                spans.push(Span {
                    start: token_start,
                    end: route_end,
                    kind: SpanKind::ActiveTaskRoute,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                spans.push(Span {
                    start: route_end + 1,
                    end: token_start + link_end,
                    kind: SpanKind::ActiveTaskBlockId,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                if let Some((name_start, name_end)) = name_range
                    && name_end > name_start
                {
                    spans.push(Span {
                        start: token_start + name_start,
                        end: token_start + name_end,
                        kind: SpanKind::PomodoroName,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some(offset) = start_offset {
                    if pomodoro_close.is_some() {
                        let close_op_len = pomodoro_close
                            .as_ref()
                            .map(|spec| 1 + spec.operator_len())
                            .unwrap_or(2);
                        spans.push(Span {
                            start: token_start + offset,
                            end: token_start + offset + close_op_len,
                            kind: SpanKind::PomodoroClose,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                        if let Some((start, end)) = close_in_progress {
                            spans.push(Span {
                                start: token_start + start,
                                end: token_start + end,
                                kind: SpanKind::PomodoroCloseInProgress,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                        if let Some((start, end)) = close_park {
                            spans.push(Span {
                                start: token_start + start,
                                end: token_start + end,
                                kind: SpanKind::PomodoroClosePark,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                        if let Some((start, end)) = close_complete {
                            spans.push(Span {
                                start: token_start + start,
                                end: token_start + end,
                                kind: SpanKind::PomodoroCloseComplete,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                        if let Some((start, end)) = close_drop {
                            spans.push(Span {
                                start: token_start + start,
                                end: token_start + end,
                                kind: SpanKind::PomodoroCloseDrop,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                    } else {
                        for (start, end) in start_ranges {
                            if end > start {
                                spans.push(Span {
                                    start: token_start + start,
                                    end: token_start + end,
                                    kind: SpanKind::PomodoroStart,
                                    project_note: None,
                                    title: None,
                                    key: None,
                                    section_action: None,
                                });
                            }
                        }
                    }
                }
                local_destination_markers.push(LocalDestinationMarker {
                    start: token_start,
                    end: token_end,
                    text: caret.token.text.to_string(),
                    mode: EditorMode::PomodoroLink,
                    route: route.clone(),
                    block_id: block_id.clone(),
                    section: section.clone(),
                });
                local_destination_marker = local_destination_markers
                    .last()
                    .map(|marker| marker.text.clone());
                // Masked `%z` is invisible to leftover-token conflict
                // detection; the snooze gate below reports the single
                // failure, matching execution.
                if !seen.snooze {
                    if seen.schedule {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "invalid_pomodoro_link",
                            message: POMODORO_LINK_SCHEDULE_CONFLICT_ERROR
                                .to_string(),
                            range: Some((token_start, token_end)),
                            rewrite: None,
                        });
                    } else if seen.priority {
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "invalid_pomodoro_link",
                            message: POMODORO_LINK_PRIORITY_CONFLICT_ERROR
                                .to_string(),
                            range: Some((token_start, token_end)),
                            rewrite: None,
                        });
                    } else if seen.clip && pomodoro_close.is_some() {
                        // A non-close `^route:id` files its `%c` as notes
                        // on the linked task; only a close refuses.
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "invalid_pomodoro_link",
                            message: POMODORO_LINK_CLIP_CONFLICT_ERROR
                                .to_string(),
                            range: Some((token_start, token_end)),
                            rewrite: None,
                        });
                    } else if let Some(message) = conflict {
                        let trailing = parent_line
                            .text
                            .get(token_end.saturating_sub(parent_line.start)..)
                            .unwrap_or_default()
                            .trim();
                        let operator_error =
                            super::item::pomodoro_link_operator_body_error(
                                parent_line.text,
                                trailing,
                                caret.token.text,
                            );
                        let (message, conflict_range) = match operator_error {
                            Some(operator_error) => {
                                let start = parent_line
                                    .text
                                    .find(trailing)
                                    .map(|start| parent_line.start + start)
                                    .unwrap_or(token_start);
                                (
                                    operator_error,
                                    Some((start, start + trailing.len())),
                                )
                            }
                            None => (message, Some((token_start, token_end))),
                        };
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "invalid_pomodoro_link",
                            message,
                            range: conflict_range,
                            rewrite: None,
                        });
                    }
                }
            }
            CaretItemKind::CloseIncomplete {
                route: caret_route,
                block_id: caret_block,
                close: caret_close,
                link_end,
                suffix_offset,
                close_in_progress,
                close_park,
                close_complete,
                close_drop,
                separator_range,
                conflict,
            } => {
                // A dangling separator is an editing state: mode
                // `incomplete` needing `pomodoro_close_task`, the partial
                // spec, the spans typed so far, and one
                // `interactive_placeholder` span over the separator. An item
                // conflict (extra text, child lines) wins instead and
                // reports like a complete link conflict.
                mode = EditorMode::PomodoroLink;
                body = if caret.solo_parent {
                    String::new()
                } else {
                    body
                };
                let route_end = token_start + 1 + caret_route.len();
                route = Some(caret_route);
                section = None;
                block_id = Some(caret_block);
                pomodoro_start = None;
                pomodoro_close = Some(caret_close);
                spans.push(Span {
                    start: token_start,
                    end: route_end,
                    kind: SpanKind::ActiveTaskRoute,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                spans.push(Span {
                    start: route_end + 1,
                    end: token_start + link_end,
                    kind: SpanKind::ActiveTaskBlockId,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                let close_op_len = pomodoro_close
                    .as_ref()
                    .map(|spec| 1 + spec.operator_len())
                    .unwrap_or(2);
                spans.push(Span {
                    start: token_start + suffix_offset,
                    end: token_start + suffix_offset + close_op_len,
                    kind: SpanKind::PomodoroClose,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                if let Some((start, end)) = close_in_progress {
                    spans.push(Span {
                        start: token_start + start,
                        end: token_start + end,
                        kind: SpanKind::PomodoroCloseInProgress,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = close_park {
                    spans.push(Span {
                        start: token_start + start,
                        end: token_start + end,
                        kind: SpanKind::PomodoroClosePark,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = close_complete {
                    spans.push(Span {
                        start: token_start + start,
                        end: token_start + end,
                        kind: SpanKind::PomodoroCloseComplete,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = close_drop {
                    spans.push(Span {
                        start: token_start + start,
                        end: token_start + end,
                        kind: SpanKind::PomodoroCloseDrop,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                spans.push(Span {
                    start: token_start + separator_range.0,
                    end: token_start + separator_range.1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                local_destination_markers.push(LocalDestinationMarker {
                    start: token_start,
                    end: token_end,
                    text: caret.token.text.to_string(),
                    mode: EditorMode::PomodoroLink,
                    route: route.clone(),
                    block_id: block_id.clone(),
                    section: section.clone(),
                });
                local_destination_marker = local_destination_markers
                    .last()
                    .map(|marker| marker.text.clone());
                if seen.snooze {
                    // Masked `%z` is invisible to leftover-token conflict
                    // detection; keep pomodoro_link so the snooze gate
                    // reports the single failure.
                } else if seen.schedule {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_SCHEDULE_CONFLICT_ERROR
                            .to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if seen.priority {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_PRIORITY_CONFLICT_ERROR
                            .to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if seen.clip {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_CLIP_CONFLICT_ERROR.to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if let Some(message) = conflict {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message,
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else {
                    mode = EditorMode::Incomplete;
                    needs = vec![Need::PomodoroCloseTask];
                }
            }
            CaretItemKind::CloseInvalid {
                message,
                range,
                conflict,
            } => {
                // A malformed selection reports `pomodoro_link` with a
                // precise `invalid_pomodoro_close` diagnostic and no spec.
                // An item conflict (extra text, child lines, masked `%s` /
                // `%p` / `%c`) wins instead, exactly like execution.
                // Masked `%z` defers to the snooze gate.
                mode = EditorMode::PomodoroLink;
                if caret.solo_parent {
                    body = String::new();
                }
                if seen.snooze {
                    // snooze gate owns the diagnostic
                } else if seen.schedule {
                    caret_diagnosed = true;
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_SCHEDULE_CONFLICT_ERROR
                            .to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if seen.priority {
                    caret_diagnosed = true;
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_PRIORITY_CONFLICT_ERROR
                            .to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if seen.clip {
                    caret_diagnosed = true;
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: POMODORO_LINK_CLIP_CONFLICT_ERROR.to_string(),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else if let Some(conflict) = conflict {
                    caret_diagnosed = true;
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_link",
                        message: conflict,
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    });
                } else {
                    caret_diagnosed = true;
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message,
                        range: Some((
                            token_start + range.0,
                            token_start + range.1,
                        )),
                        rewrite: None,
                    });
                }
            }
            CaretItemKind::Partial {
                route: partial_route,
            } => {
                mode = EditorMode::Incomplete;
                body = String::new();
                route = partial_route;
                section = None;
                block_id = None;
                needs = vec![Need::ActiveTask];
                pomodoro_start = None;
                pomodoro_close = None;
                local_destination_markers.push(LocalDestinationMarker {
                    start: token_start,
                    end: token_end,
                    text: caret.token.text.to_string(),
                    mode: EditorMode::Incomplete,
                    route: route.clone(),
                    block_id: None,
                    section: None,
                });
                local_destination_marker = local_destination_markers
                    .last()
                    .map(|marker| marker.text.clone());
                spans.push(Span {
                    start: token_start,
                    end: token_end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            CaretItemKind::NamePartial {
                route: partial_route,
                block_id: partial_block,
                link_end,
                name_range,
                start_offset: _,
                start_ranges,
                start: partial_start,
            } => {
                mode = EditorMode::Incomplete;
                body = String::new();
                route = Some(partial_route);
                section = None;
                block_id = Some(partial_block);
                needs = vec![Need::PomodoroName];
                pomodoro_start = partial_start;
                pomodoro_close = None;
                let route_end =
                    token_start + 1 + route.as_deref().unwrap_or("").len();
                spans.push(Span {
                    start: token_start,
                    end: route_end,
                    kind: SpanKind::ActiveTaskRoute,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                spans.push(Span {
                    start: route_end + 1,
                    end: token_start + link_end,
                    kind: SpanKind::ActiveTaskBlockId,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                for (start, end) in start_ranges {
                    if end > start {
                        spans.push(Span {
                            start: token_start + start,
                            end: token_start + end,
                            kind: SpanKind::PomodoroStart,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                }
                spans.push(Span {
                    start: token_start + name_range.0 - 1,
                    end: token_start + name_range.0,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            CaretItemKind::Invalid { message } => {
                caret_diagnosed = true;
                mode = EditorMode::PomodoroLink;
                if caret.solo_parent {
                    body = String::new();
                }
                // Close-suffix conflicts keep the `pomodoro_link` mode but
                // report `invalid_pomodoro_close`, mirroring the `@` path:
                // the `#name` component is the precise range for `#name=x`.
                let (code, range) = if message.starts_with("`=x` always closes")
                {
                    let text = caret.token.text;
                    let hash = text.find('#').unwrap_or(text.len());
                    let eq = text.find('=').unwrap_or(text.len());
                    (
                        "invalid_pomodoro_close",
                        Some((token_start + hash, token_start + eq)),
                    )
                } else if message == POMODORO_CLOSE_PROJECT_NOTE_ERROR {
                    ("invalid_pomodoro_close", Some((token_start, token_end)))
                } else {
                    ("invalid_pomodoro_link", Some((token_start, token_end)))
                };
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code,
                    message,
                    range,
                    rewrite: None,
                });
            }
        }
    }

    // Dependency ownership (`dependency_target`), incomplete needs, and
    // mode-specific rejections. An explicit `@route+id` selects the
    // existing parent even with child-bullet text; a bare solo
    // `@route:id` alongside modifiers is the narrow colon alias for the
    // same; anything else with a dependent resolves to a new task (or an
    // ownerless incomplete), while section bullets, note constructions,
    // ledger links, and session operators reject the modifiers. A sealed
    // project refuses only its own line's: each task row owns the ones on
    // its line, assigned below once the rows are final.
    let mut dependency_target: Option<DependencyTarget> = None;
    let rows_own_relationships = sealed_project && !has_caret_item;
    let parent_relationships = rows_own_relationships
        .then(|| parent_line_relationships(&relationship_lines));
    if !item_dependencies.is_empty() {
        diagnostics
            .extend(invalid_relationship_diagnostics(&item_dependencies));
        let parent_marker = parent_parse.marker.as_ref();
        let caret_aliased = has_caret_item
            && body.is_empty()
            && section.is_none()
            && pomodoro_start.is_none()
            && pomodoro_close.is_none()
            && matches!(
                mode,
                EditorMode::PomodoroLink | EditorMode::Incomplete
            );
        let aliased = (mode == EditorMode::PomodoroLink
            && !has_caret_item
            && parent_marker.is_some_and(|marker| {
                marker.mode == EditorMode::PomodoroTask
                    && marker.section.is_none()
                    && marker.pomodoro_start.is_none()
                    && marker.pomodoro_close.is_none()
            })
            && body.is_empty())
            || (caret_aliased && mode == EditorMode::PomodoroLink);
        if let Some(own) = parent_relationships.as_ref() {
            if !own.is_empty() {
                diagnostics.push(dependency_unsupported_target_diagnostic(
                    EditorMode::ProjectNote,
                    None,
                    own.sigil(),
                ));
            }
        } else if has_explicit_toggle {
            diagnostics.push(invalid_dependency_target_diagnostic(
                local_destination_marker.as_deref().unwrap_or("@route+id"),
                spans.iter().find_map(|span| {
                    (span.kind == SpanKind::TaskToggleExplicitToggle)
                        .then_some((span.start, span.end))
                }),
                item_dependencies.sigil(),
            ));
        } else if mode == EditorMode::TaskToggle
            && parent_marker.is_some_and(|marker| {
                matches!(marker.mode, EditorMode::SubBullet)
            })
        {
            let owner =
                local_destination_marker.as_deref().unwrap_or("@route+id");
            if owner_marker_is_suffixed(owner) {
                diagnostics.push(invalid_dependency_target_diagnostic(
                    owner,
                    local_destination_markers
                        .first()
                        .map(|marker| (marker.start, marker.end)),
                    item_dependencies.sigil(),
                ));
            } else if let Some(target) =
                existing_dependency_target(&route, &block_id)
            {
                mode = EditorMode::TaskDependency;
                if let Some(index) = own_local_destination_marker_index {
                    local_destination_markers[index].mode =
                        EditorMode::TaskDependency;
                }
                dependency_target = Some(target);
            }
        } else if aliased
            && let Some(target) = existing_dependency_target(&route, &block_id)
        {
            mode = EditorMode::TaskDependency;
            if let Some(index) = own_local_destination_marker_index {
                local_destination_markers[index].mode =
                    EditorMode::TaskDependency;
            } else if let Some(index) = local_destination_markers
                .iter()
                .position(|marker| marker.text.starts_with('^'))
            {
                local_destination_markers[index].mode =
                    EditorMode::TaskDependency;
            }
            dependency_target = Some(target);
        } else if mode == EditorMode::PomodoroLink {
            if !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "invalid_pomodoro_link")
            {
                diagnostics.push(invalid_dependency_target_diagnostic(
                    local_destination_marker.as_deref().unwrap_or("@route:id"),
                    local_destination_markers
                        .first()
                        .map(|marker| (marker.start, marker.end)),
                    item_dependencies.sigil(),
                ));
            }
        } else if mode == EditorMode::SubBullet
            && let Some(target) = existing_dependency_target(&route, &block_id)
        {
            dependency_target = Some(target);
        } else if mode == EditorMode::Incomplete
            && body.is_empty()
            && block_id.is_none()
            && let Some(pending) = pending_colon_dependency_target(
                &route,
                local_destination_marker
                    .as_deref()
                    .or(parent_parse.marker_text.as_deref()),
            )
        {
            dependency_target = Some(pending);
        } else if matches!(mode, EditorMode::Task | EditorMode::PomodoroTask) {
            if body.is_empty() && !has_local_destination {
                mode = EditorMode::Incomplete;
            } else {
                dependency_target = Some(DependencyTarget {
                    kind: DependencyTargetKind::NewTask,
                    route: route.clone(),
                    block_id: block_id.clone(),
                    inherited: false,
                });
            }
        } else if mode != EditorMode::Incomplete {
            diagnostics.push(dependency_unsupported_target_diagnostic(
                mode,
                None,
                item_dependencies.sigil(),
            ));
        }
        // A note-less owner with first-level bullets is the multi-note
        // form: the bullets are notes, so the text diagnostic only applies
        // when item-wide markers are also present.
        let multi_note_form = !seen.schedule
            && !seen.priority
            && sub_bullets.iter().any(|bullet| bullet.depth.is_first());
        // `@route+id &dep %c` keeps the target as owner: `%c` is
        // line-owned and files clipboard notes on it, so only a link
        // (`@route:id`) still treats `%c` as an extra needing text.
        let clip_needs_text = seen.clip && mode != EditorMode::SubBullet;
        // A `z:` on an existing-task link (`@route:id`, `^route:id`)
        // refuses as a snooze conflict before this ownership gate runs,
        // exactly like `bob capture`: suppress the relationship
        // diagnostic there so the snooze failure stays single. Other
        // shapes keep the relationship-first order both paths share.
        let snooze_link_scope = seen.snooze
            && body.is_empty()
            && (mode == EditorMode::PomodoroLink
                || local_destination_marker.as_deref().is_some_and(|marker| {
                    marker.contains(':') || marker.starts_with('^')
                }));
        if matches!(
            dependency_target.as_ref().map(|target| &target.kind),
            Some(DependencyTargetKind::ExistingTask)
        ) && body.is_empty()
            && (seen.schedule
                || seen.priority
                || clip_needs_text
                || (!sub_bullets.is_empty() && !multi_note_form))
            && !snooze_link_scope
        {
            let owner =
                local_destination_marker.as_deref().unwrap_or("@route+id");
            let (offending, range) = if let Some(span) = spans
                .iter()
                .filter(|span| {
                    matches!(
                        span.kind,
                        SpanKind::Schedule
                            | SpanKind::Priority
                            | SpanKind::Directive
                    )
                })
                .min_by_key(|span| span.start)
            {
                (
                    item.source
                        .get(span.start..span.end)
                        .filter(|token| !token.trim().is_empty())
                        .map(str::to_string)
                        .or_else(|| {
                            super::directive::first_task_occurrence_on_line(
                                directive_occurrences,
                                span.start,
                                span.end,
                            )
                            .map(super::directive::display_token)
                        })
                        .unwrap_or_else(|| "$2".to_string()),
                    Some((span.start, span.end)),
                )
            } else if seen.clip {
                // `%c` is masked before this pass, so the directive span is
                // attached later. Name the extra from the seeded clip flag.
                ("%c".to_string(), None)
            } else {
                let child_range = item.lines.iter().skip(1).find_map(|line| {
                    matches!(
                        classify_authored_line_capped(line.raw, TWO_LEVEL_CAP),
                        AuthoredLineClass::Item(_)
                    )
                    .then_some((line.raw.start, line.raw.end))
                });
                ("child bullets".to_string(), child_range)
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "relationship_needs_text",
                message: relationship_needs_text_error(
                    &offending,
                    owner,
                    &relation_modifier_raws(&item_dependencies),
                ),
                range,
                rewrite: None,
            });
        }

        push_relationship_needs(&mut needs, &item_dependencies);
        if pomodoro_close.is_some()
            && !item_dependencies.blocked_entries.is_empty()
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "invalid_dependency_target",
                message: close_blocked_task_error(
                    local_destination_marker
                        .as_deref()
                        .unwrap_or("@route:id=x"),
                ),
                range: item_dependencies
                    .blocked_entries
                    .first()
                    .map(|entry| (entry.start, entry.end)),
                rewrite: None,
            });
        }
        if dependency_target.is_none()
            && !parent_relationships
                .as_ref()
                .is_some_and(ItemDependencySet::is_empty)
            && !matches!(
                mode,
                EditorMode::Task
                    | EditorMode::PomodoroTask
                    | EditorMode::SubBullet
                    | EditorMode::TaskDependency
            )
            && !needs.contains(&Need::DependencyTarget)
        {
            needs.push(Need::DependencyTarget);
        }
    }

    // A relationship failure already reported above owns the item:
    // `bob capture` checks ownership before the snooze gate on these
    // shapes, so the snooze gate stays quiet and both paths report
    // the same single first failure.
    let relationship_fired = diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "relationship_needs_text");
    // An ineligible explicit toggle (`!` with body text, children, or
    // other markers) already reported `unsupported_explicit_toggle` above:
    // the snooze gate stays quiet so `bob capture` and `capture-parse`
    // report the same single first failure.
    let toggle_already_refused = has_explicit_toggle && !toggle_eligible;
    if snooze_active
        && (mode != EditorMode::PomodoroLink || has_caret_item)
        && !caret_diagnosed
        && !fanned_run_snooze
        && !toggle_already_refused
        && !relationship_fired
    {
        // A masked `%n` flips the mode to PomodoroNote after this gate
        // runs, so test the directive flag itself: `bob capture` refuses
        // the note kind the same way.
        let message = if has_note {
            Some(super::snooze::snooze_unsupported_kind_error(
                snooze_editor_unsupported_detail(EditorMode::PomodoroNote),
            ))
        } else {
            match mode {
                EditorMode::PomodoroLink => {
                    if !sub_bullets.is_empty() {
                        Some(super::snooze::snooze_existing_children_error())
                    } else if seen.schedule {
                        Some(super::snooze::snooze_schedule_conflict_error())
                    } else if seen.priority {
                        Some(super::snooze::snooze_priority_conflict_error())
                    } else if seen.clip {
                        Some(super::snooze::snooze_existing_clip_error())
                    } else if pomodoro_start.is_some() {
                        Some(super::snooze::snooze_start_conflict_error())
                    } else if pomodoro_close.is_some() {
                        Some(super::snooze::snooze_close_conflict_error())
                    } else if section.is_some() {
                        Some(super::snooze::snooze_session_conflict_error())
                    } else {
                        None
                    }
                }
                EditorMode::PomodoroTask => {
                    if seen.schedule {
                        Some(super::snooze::snooze_schedule_conflict_error())
                    } else if seen.priority {
                        Some(super::snooze::snooze_priority_conflict_error())
                    } else if pomodoro_start.is_some() {
                        Some(super::snooze::snooze_start_conflict_error())
                    } else if pomodoro_close.is_some() {
                        Some(super::snooze::snooze_close_conflict_error())
                    } else if section.is_some() {
                        Some(super::snooze::snooze_session_conflict_error())
                    } else {
                        None
                    }
                }
                EditorMode::Task => {
                    if seen.schedule {
                        Some(super::snooze::snooze_schedule_conflict_error())
                    } else if seen.priority {
                        Some(super::snooze::snooze_priority_conflict_error())
                    } else {
                        None
                    }
                }
                EditorMode::TaskToggle => {
                    Some(super::snooze::snooze_drop_conflict_error())
                }
                EditorMode::Incomplete => None,
                _ => Some(super::snooze::snooze_unsupported_kind_error(
                    snooze_editor_unsupported_detail(mode),
                )),
            }
        };
        if let Some(message) = message {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: super::snooze::INVALID_SNOOZE_CODE,
                message,
                range: snooze_span,
                rewrite: None,
            });
        }
    }

    if let Some(local_marker) = local_destination_marker.as_deref() {
        for declaration in &declarations {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: "global_destination_shadowed",
                message: global_destination_shadowed_warning(
                    local_marker,
                    declaration.token.text,
                ),
                range: Some((declaration.token.start, declaration.token.end)),
                rewrite: None,
            });
        }
    }

    if mode == EditorMode::PomodoroNote {
        for span in &spans {
            let message = match span.kind {
                SpanKind::Schedule => pomodoro_note_schedule_conflict_error(),
                SpanKind::Priority => pomodoro_note_priority_conflict_error(),
                _ => continue,
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "pomodoro_note_conflict",
                message,
                range: Some((span.start, span.end)),
                rewrite: None,
            });
        }
    }

    // A bare `- #` rewrites the mode to `Incomplete`, so the bullet
    // target is classified from the mode on entry.
    let entry_mode = mode;
    attach_drawer_bullet_metadata(
        item,
        &mut mode,
        &body,
        section.as_deref(),
        &mut needs,
        &mut spans,
        &mut diagnostics,
        &mut sub_bullets,
        options.known_drawer_keys,
        directive_occurrences,
    );
    let drawer_bullet_target = super::drawer_bullet::classify_target(
        entry_mode,
        route.as_deref(),
        block_id.as_deref(),
        &body,
        section.as_deref(),
        super::drawer_bullet::item_has_first_level_line(item),
        spans
            .iter()
            .any(|span| span.kind == SpanKind::TaskToggleExplicitToggle),
    );
    // Requirement positions resolve from the mode on entry too, once the
    // item's shape is final.
    let item_mark_range = parent_parse.body_tokens.first().and_then(|token| {
        let offset = token.start.checked_sub(parent_line.start)?;
        checkbox_range(parent_line.text.get(offset..)?, token.start)
    });
    let had_sub_bullets = !sub_bullets.is_empty();
    let req_host = if has_note {
        ReqHost::Ineligible
    } else {
        ReqHost::from_mode(entry_mode, &body, section.as_deref())
    };
    let req_markers = super::req_bullets::apply_to_editor(
        req_host,
        &body,
        item_mark_range,
        (parent_line.start, parent_line.end),
        REQ_FREE_LEVELS,
        &mut sub_bullets,
        &req_lines,
        &mut spans,
        &mut diagnostics,
    );
    let mut dependencies = item_dependencies.dependency_entries();
    let mut blocked_tasks = item_dependencies.blocked_task_entries();
    let mut relations = item_dependencies.relation_entries();
    if rows_own_relationships && !relationship_lines.is_empty() {
        for misplaced in assign_row_relationships(
            &relationship_lines,
            item.source,
            &mut sub_bullets,
        ) {
            // The ID and move rules already refuse a row that names a task
            // without text or adds text to a move: one error per line.
            let refused_line = matches!(
                misplaced.reason,
                MisplacedReason::Move | MisplacedReason::NoTaskText
            ) && item.lines.iter().any(|line| {
                let line = line.raw.start..line.raw.end;
                line.contains(&misplaced.start)
                    && diagnostics.iter().any(|diagnostic| {
                        diagnostic.severity == Severity::Error
                            && diagnostic
                                .range
                                .is_some_and(|(start, _)| line.contains(&start))
                    })
            });
            if refused_line {
                continue;
            }
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: MISPLACED_PROJECT_RELATIONSHIP_CODE,
                message: misplaced.message,
                range: Some((misplaced.start, misplaced.end)),
                rewrite: None,
            });
        }
        let owner = |start: usize| {
            relationship_owner(start, parent_line.end, &sub_bullets)
        };
        for entry in dependencies.iter_mut().chain(&mut blocked_tasks) {
            entry.owner = owner(entry.start);
        }
        for entry in &mut relations {
            entry.owner = owner(entry.start);
        }
    }
    // A note-less `@route+id` whose only bullets were empty requirement
    // placeholders reads like `@route+id` plus a marker-only `- ` row:
    // the same recipe edit, tag edit, or task toggle `bob capture` executes.
    if (sase_marker_only || !has_sase_op)
        && mode == EditorMode::SubBullet
        && had_sub_bullets
        && sub_bullets.is_empty()
        && body.is_empty()
        && section.is_none()
        && !seen.schedule
        && !seen.priority
        && !seen.clip
    {
        mode = if sase_marker_only {
            EditorMode::TaskSaseBlock
        } else if task_tags_only {
            EditorMode::TaskTag
        } else {
            EditorMode::TaskToggle
        };
        rekind_sub_bullet_spans(&mut spans);
        if let Some(marker) = own_local_destination_marker_index
            .and_then(|index| local_destination_markers.get_mut(index))
        {
            marker.mode = mode;
        }
    }
    // A note-less `@route+id` with first-level bullets refuses item-wide
    // `%s`/`%p` (bob-cli-gk): execution refuses in `resolve_sub_bullet_kind`
    // and the planner backstop, and the shared resolver owns the copy.
    // `%c` is handled in `attach_clip_incompatible_kind`, which runs after
    // this return; schedule and priority land here.
    if mode == EditorMode::SubBullet
        && body.trim().is_empty()
        && sub_bullets.iter().any(|bullet| bullet.depth.is_first())
        && !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "multi_note_marker")
    {
        let schedule_span = spans
            .iter()
            .find(|span| matches!(span.kind, SpanKind::Schedule));
        let priority_span = spans
            .iter()
            .find(|span| matches!(span.kind, SpanKind::Priority));
        let refusal = if seen.schedule {
            let offset = schedule_span
                .and_then(|span| item.source.get(span.start..span.end))
                .and_then(|token| {
                    token.strip_prefix("%s").and_then(|rest| {
                        if rest.is_empty() {
                            Some(1)
                        } else {
                            rest.parse::<u64>().ok()
                        }
                    })
                })
                .unwrap_or(1);
            Some((
                "multi_note_marker",
                super::drawer_bullet::multi_note_schedule_error_for(
                    route.as_deref(),
                    offset,
                ),
                schedule_span.map(|span| (span.start, span.end)),
            ))
        } else if seen.priority {
            let level = priority_span
                .and_then(|span| item.source.get(span.start..span.end))
                .and_then(|token| {
                    token.strip_prefix("%p").and_then(|rest| {
                        if rest.is_empty() {
                            Some(1)
                        } else {
                            rest.parse::<u64>().ok()
                        }
                    })
                })
                .unwrap_or(1);
            Some((
                "multi_note_marker",
                super::drawer_bullet::multi_note_priority_error_for(
                    route.as_deref(),
                    level,
                ),
                priority_span.map(|span| (span.start, span.end)),
            ))
        } else {
            None
        };
        if let Some((code, message, range)) = refusal {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                message,
                range,
                rewrite: None,
            });
        }
    }

    spans.sort_by_key(|span| (span.start, span.end));
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body,
            mode,
            route,
            section,
            block_id,
            needs,
            ref_listen: false,
            pomodoro_start,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close,
            pomodoro_past: None,
            dependencies,
            blocked_tasks,
            relations,
            dependency_target,
            task_complete: None,
            list: None,
            spans,
            diagnostics,
            sub_bullets,
            has_local_destination,
            local_destination_markers,
            drawer_bullet_target,
            targets: Vec::new(),
            merge_in: None,
            req_markers,
            has_clip: seen.clip,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines,
        },
        declarations,
    }
}

fn extend_target_run_terminal_spans(
    spans: &mut Vec<Span>,
    target_run: Option<&super::item::TargetRunContext>,
    line_number: usize,
) {
    let Some(target_run) = target_run.filter(|run| run.line == line_number)
    else {
        return;
    };
    for (kind, start, end) in &target_run.terminal_spans {
        let span = Span {
            start: *start,
            end: *end,
            kind: *kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        };
        if !spans.contains(&span) {
            spans.push(span);
        }
    }
}

/// Build a [`LocalDestinationMarker`] from one line's resolved marker, when
/// that marker is a real, fully-typed destination. An incomplete marker
/// (still being typed, e.g. a bare `@`) is not one of the eight local
/// destination marker forms `rewrite_draft` reasons about, so it is filtered
/// out here rather than at every call site.
pub(super) fn complete_local_destination_marker(
    marker_text: Option<&str>,
    marker: Option<&MarkerParse>,
) -> Option<LocalDestinationMarker> {
    let marker = marker?;
    if marker.mode == EditorMode::Incomplete {
        return None;
    }
    let text = marker_text?;
    let first = marker.spans.first()?;
    let last = marker.spans.last()?;
    Some(LocalDestinationMarker {
        start: first.start,
        end: last.end,
        text: text.to_string(),
        mode: marker.mode,
        route: marker.route.clone(),
        block_id: marker.block_id.clone(),
        section: marker.section.clone(),
    })
}

pub(crate) fn editor_item_at(
    raw_text: &str,
    cursor: usize,
) -> Option<EditorItemParse> {
    editor_item_at_with(raw_text, cursor, &EditorParseOptions::routing_off())
}

pub(crate) fn editor_item_at_with(
    raw_text: &str,
    cursor: usize,
    options: &EditorParseOptions<'_>,
) -> Option<EditorItemParse> {
    let index = editor_item_index_at(raw_text, cursor)?;
    parse_for_editor_with(raw_text, options)
        .items
        .into_iter()
        .find(|item| item.index == index)
}

/// Index of the item that owns `cursor`.
pub(crate) fn editor_item_index_at(
    raw_text: &str,
    cursor: usize,
) -> Option<usize> {
    let draft = split_capture_draft(raw_text);
    let found = draft.items.iter().find(|item| {
        item.lines
            .iter()
            .any(|line| cursor >= line.raw.start && cursor <= line.raw.end)
            || item.sase_recipe_lines.iter().any(|recipe| {
                cursor >= recipe.line_start && cursor <= recipe.line_end
            })
    });
    // A cursor or diagnostic on a header line belongs to the list's first
    // item: per-bullet items hold zero-copy bullet slices, so the header
    // line itself sits in no item's range.
    match found {
        Some(item) => Some(item.index),
        None => {
            let header =
                split_physical_lines(raw_text).into_iter().find(|line| {
                    cursor >= line.start
                        && cursor <= line.end
                        && detect_list_header(line).is_some()
                })?;
            draft
                .items
                .iter()
                .find(|item| {
                    item.list.as_ref().is_some_and(|list| {
                        !list.ownerless
                            && list.header_start == header.start
                            && list.header_end == header.end
                    })
                })
                .map(|item| item.index)
        }
    }
}
