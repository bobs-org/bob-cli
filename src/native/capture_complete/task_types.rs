//! Read-only task-type candidates for capture's `#<type>` marker.

use std::{collections::BTreeSet, path::Path};

use super::{
    model::{
        CompleteError, TaskTypeCandidate, TaskTypeEffect, TaskTypeLead,
        TaskTypeRewrite,
    },
    pomodoros::resolve_task_suggestion,
    support::bounded_warning,
};
use crate::native::{
    capture, capture_language,
    capture_language::{
        replacement_for, resolve_accepted_type_name, selector_slug,
    },
    capture_language::{
        EditorItemParse, EditorMode, EditorParseOptions, SpanKind,
    },
    capture_notebooks, capture_record, config,
    config::capture::TypeLeadsConfig,
    env,
    plan_budget::normalize_component,
    pomodoro_themes::{self, preselect::MenuSuggestion, Catalog, ThemeRef},
    task_fields::canonical_theme_name,
};

pub(super) struct TaskTypeContext {
    pub(super) candidates: Vec<TaskTypeCandidate>,
    pub(super) configured_types: Option<Vec<super::auto_apply::ConfiguredType>>,
    pub(super) subject: &'static str,
    pub(super) suggestion: Option<MenuSuggestion>,
    pub(super) warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct TypeRow {
    name: String,
    key: String,
    origin: &'static str,
    last_used: Option<String>,
    days_used: Option<u32>,
    hidden: bool,
    accelerator: Option<char>,
}

pub(super) fn build(
    bob_dir: &Path,
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    editor_item: Option<&EditorItemParse>,
) -> Result<TaskTypeContext, CompleteError> {
    let (leads, accelerators) =
        config::load_type_capture_configs(&config::config_path());
    build_inner(
        bob_dir,
        raw_text,
        field,
        editor_item,
        false,
        Some(&leads),
        Some(&accelerators),
    )
}

pub(super) fn build_for_shell(
    bob_dir: &Path,
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    editor_item: Option<&EditorItemParse>,
) -> Result<TaskTypeContext, CompleteError> {
    // Shell completion never carries leads: it passes no config, so every
    // row serializes exactly as before.
    build_inner(bob_dir, raw_text, field, editor_item, true, None, None)
}

fn build_inner(
    bob_dir: &Path,
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    editor_item: Option<&EditorItemParse>,
    include_all_visible: bool,
    leads: Option<&TypeLeadsConfig>,
    accelerators: Option<&config::TypeAcceleratorsConfig>,
) -> Result<TaskTypeContext, CompleteError> {
    let today = env::current_datetime().date();
    let mut extra_keys = BTreeSet::new();
    if !field.query.is_empty() {
        let key = normalize_component(&field.query);
        if !key.is_empty() {
            extra_keys.insert(key);
        }
    }
    let catalog =
        Catalog::load_for_completion(bob_dir, today, extra_keys, None)
            .map_err(|error| CompleteError::io(error.to_string()))?;
    let mut warnings = catalog
        .warnings()
        .iter()
        .cloned()
        .map(bounded_warning)
        .collect::<Vec<_>>();
    if let Some(accelerators) = accelerators {
        warnings
            .extend(accelerators.warnings.iter().cloned().map(bounded_warning));
    }

    let existing = editor_item
        .and_then(|item| item.dependency_target.as_ref())
        .filter(|target| {
            target.kind
                == crate::native::capture_language::DependencyTargetKind::ExistingTask
        });
    // A solo whole-item link is itself the task target. The editor parser
    // reserves `dependency_target` for relationship owners, so also read the
    // route and block id from the existing-link form here. An empty `#` on
    // that link makes the editor mode incomplete while it reports the need.
    let has_new_task_id = editor_item.is_some_and(|item| {
        item.spans
            .iter()
            .any(|span| span.kind == SpanKind::TaskBlockId)
    });
    let whole_item_link = editor_item.filter(|item| {
        matches!(
            item.mode,
            crate::native::capture_language::EditorMode::PomodoroLink
                | crate::native::capture_language::EditorMode::Incomplete
        ) && item
            .spans
            .iter()
            .any(|span| span.kind == SpanKind::PomodoroRoute)
            && item
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::PomodoroBlockId)
    });
    let whole_item_toggle = editor_item.filter(|item| {
        item.spans
            .iter()
            .any(|span| span.kind == SpanKind::TaskToggleBlockId)
    });
    let sub_bullet_existing = editor_item.is_some_and(|item| {
        let has_target = item.route.is_some()
            && item.block_id.is_some()
            && !item.body.trim().is_empty();
        if !has_target {
            return false;
        }
        if matches!(
            item.mode,
            crate::native::capture_language::EditorMode::SubBullet
        ) {
            return true;
        }
        // A bare `#` flips the editor mode to Incomplete but leaves the
        // parsed ownership and spans intact. Derive the existing child target
        // from the SubBullet spans so an empty query reports the same
        // subject as its typed form. A new `@route^id` task carries
        // TaskBlockId spans instead and stays `new`.
        if matches!(
            item.mode,
            crate::native::capture_language::EditorMode::Incomplete
        ) {
            return item
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::SubBulletRoute)
                && item
                    .spans
                    .iter()
                    .any(|span| span.kind == SpanKind::SubBulletBlockId);
        }
        false
    });
    let subject = if !has_new_task_id
        && (existing.is_some()
            || whole_item_link.is_some()
            || whole_item_toggle.is_some()
            || sub_bullet_existing)
    {
        "existing"
    } else {
        "new"
    };
    let route: &str = existing
        .and_then(|target| target.route.as_deref())
        .or_else(|| whole_item_link.and_then(|item| item.route.as_deref()))
        .or_else(|| whole_item_toggle.and_then(|item| item.route.as_deref()))
        .or_else(|| editor_item.and_then(|item| item.route.as_deref()))
        .unwrap_or(capture::inbox_route());
    let block_id = existing
        .and_then(|target| target.block_id.as_deref())
        .or_else(|| whole_item_link.and_then(|item| item.block_id.as_deref()))
        .or_else(|| whole_item_toggle.and_then(|item| item.block_id.as_deref()))
        .or_else(|| {
            sub_bullet_existing
                .then_some(
                    editor_item.and_then(|item| item.block_id.as_deref()),
                )
                .flatten()
        });
    let suggestion = resolve_task_suggestion(
        bob_dir,
        route,
        block_id,
        &catalog,
        &mut warnings,
    );
    let inherited = suggestion.as_ref().and_then(|suggestion| {
        if subject == "existing"
            && suggestion.source
                == pomodoro_themes::suggest::SuggestionSource::Task
        {
            suggestion
                .inherited
                .as_ref()
                .and_then(|inherited| inherited.as_deref())
        } else {
            Some(suggestion)
        }
    });
    let current_key = suggestion
        .as_ref()
        .map(|suggestion| suggestion.theme.key.as_str());
    let inherited_key =
        inherited.map(|suggestion| suggestion.theme.key.as_str());
    let inherited_label = inherited.map(|suggestion| suggestion.label.clone());
    let has_current_field = subject == "existing"
        && suggestion.as_ref().is_some_and(|suggestion| {
            suggestion.source
                == pomodoro_themes::suggest::SuggestionSource::Task
        });
    let leading = crate::native::capture_language::task_type_completion_at(
        raw_text,
        field.replacement.1,
    )
    .is_some_and(|marker| marker.leading);

    let rows = rows_in_empty_order(&catalog, &field.query, accelerators);
    let mut matched = Vec::<(u8, usize, TypeRow)>::new();
    for (order, row) in rows.into_iter().enumerate() {
        let rank = if row.accelerator.is_some_and(|letter| {
            field.query.len() == 1
                && field.query.as_bytes()[0].to_ascii_lowercase() as char
                    == letter
        }) {
            Some(1)
        } else {
            match_rank(&row.name, &row.key, &field.query)
        };
        if field.query.is_empty() {
            matched.push((0, order, row));
        } else if let Some(rank) = rank
            && (!row.hidden || rank == 0)
        {
            matched.push((rank, order, row));
        } else if include_all_visible && !row.hidden {
            matched.push((3, order, row));
        }
    }
    matched.sort_by_key(|(rank, order, _)| (*rank, *order));
    if field.query.is_empty() && catalog.configured_themes().is_none() {
        matched.truncate(12);
    }
    let exact_match = matched.iter().any(|(rank, _, _)| *rank == 0);

    let mut candidates = matched
        .into_iter()
        .map(|(_, _, row)| {
            candidate(
                row.name,
                row.key,
                row.origin,
                row.last_used,
                row.days_used,
                row.hidden,
                Vec::new(),
                None,
                &catalog,
                field,
                raw_text,
                leading,
                subject,
                current_key,
                inherited_key,
                inherited_label.as_deref(),
                has_current_field,
            )
        })
        .collect::<Vec<_>>();

    if !field.query.is_empty()
        && !exact_match
        && let Some(name) = canonical_theme_name(&field.query)
        && !crate::native::reserved_tags::is_reserved_type_name(&name)
    {
        let key = normalize_component(&name);
        let mut theme = catalog.theme_ref(&key, &name);
        if catalog.configured_themes().is_some()
            && catalog.configured(&key) != Some(true)
        {
            theme.configured = Some(false);
            theme.known = false;
        }
        let similar_to =
            catalog.similar_to(&name).into_iter().take(2).collect();
        candidates.push(candidate(
            name,
            key,
            "typed",
            None,
            None,
            false,
            similar_to,
            Some(theme),
            &catalog,
            field,
            raw_text,
            leading,
            subject,
            current_key,
            inherited_key,
            inherited_label.as_deref(),
            has_current_field,
        ));
    }

    if let Some(refusal) = subject_refusal(raw_text, field, editor_item) {
        for candidate in &mut candidates {
            candidate.refused = Some(refusal);
        }
    }
    if !include_all_visible && subject == "new" {
        attach_tag_rewrites(raw_text, field, &mut candidates);
    }

    // Gate 2 (a new subject) and the leading-marker half of gate 3 are cheap,
    // so check them before `attach_leads` loads route policies or probes.
    if let Some(leads) = leads.filter(|_| subject == "new" && leading) {
        attach_leads(
            bob_dir,
            raw_text,
            field,
            editor_item,
            leads,
            &mut candidates,
        );
    }

    let suggestion = suggestion.map(|suggestion| MenuSuggestion {
        suggestion,
        fallback: None,
        create: false,
    });
    let configured_types = accelerators.and_then(|accelerators| {
        super::auto_apply::configured_types(&catalog, accelerators)
    });
    Ok(TaskTypeContext {
        candidates,
        configured_types,
        subject,
        suggestion,
        warnings,
    })
}

fn subject_refusal(
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    item: Option<&EditorItemParse>,
) -> Option<&'static str> {
    let mut probe = raw_text.to_string();
    probe.replace_range(field.replacement.0..field.replacement.1, "#bob-type");
    let parsed = capture_language::parse_for_editor(&probe);
    let index = item.map_or(0, |item| item.index);
    parsed
        .items
        .into_iter()
        .find(|item| item.index == index)?
        .diagnostics
        .into_iter()
        .any(|diagnostic| diagnostic.code == "type_marker_not_applicable")
        .then_some("type_marker_not_applicable")
}

/// Attach the optional editor-only `lead` object to eligible `task_type`
/// candidates. A candidate carries a lead only when it is not refused, its
/// key has a configured lead, the marker is leading on the item's first
/// physical line, and the editor parser proves that inserting the lead
/// preserves the item's mode and every authored marker. Shell completion
/// never reaches here (it passes no leads config), and refused rows never
/// gain one. The caller has already checked that the subject is `new` and
/// the marker is leading.
fn attach_leads(
    bob_dir: &Path,
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    editor_item: Option<&EditorItemParse>,
    leads: &TypeLeadsConfig,
    candidates: &mut [TaskTypeCandidate],
) {
    if leads.leads.is_empty() {
        return;
    }
    if lead_anchor_line_end(raw_text, field).is_none() {
        return;
    }
    let index = match editor_item {
        Some(item) => item.index,
        None => return,
    };
    // Route-aware probe options: notebook and record routes must resolve,
    // or the mode check below reads them as plain tasks. Both loaders
    // preflight lexically, so unrouted drafts pay no filesystem reads.
    // The marker swap and lead insertion never add routes, so policies
    // built on the pre-accept draft hold for D0 and D1 too.
    let notebook_policy =
        capture_notebooks::notebook_policy_for_draft(bob_dir, raw_text);
    let record_policy =
        capture_record::record_policy_for_draft(bob_dir, raw_text);
    let options = EditorParseOptions {
        url_routing: None,
        has_global_destination: false,
        record_policy: Some(&record_policy),
        question_policy: None,
        notebook_policy: Some(&notebook_policy),
        known_drawer_keys: None,
        global_route: None,
        priority_level_count: None,
        route_scopes: None,
        task_tags: None,
        machines: None,
        sase_blocks: true,
    };
    for candidate in candidates.iter_mut() {
        if candidate.refused.is_some() {
            continue;
        }
        let Some(lead_text) = leads.leads.get(&candidate.key) else {
            continue;
        };
        let lead_text = lead_text.text.clone();
        if let Some(lead) =
            probe_lead(raw_text, field, candidate, &lead_text, index, &options)
        {
            candidate.lead = Some(lead);
        }
    }
}

/// Gate 3: the marker sits on its capture item's first physical line (never
/// a child or continuation line, even though the marker lexer marks those
/// leading too). After the marker, allow an empty/whitespace-only suffix or
/// authored text separated from it by one space or tab. Returns the line end
/// on success.
fn lead_anchor_line_end(
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
) -> Option<usize> {
    let marker_start = field.replacement.0;
    let marker_end = field.replacement.1;
    if marker_start > marker_end || marker_end > raw_text.len() {
        return None;
    }
    let draft = capture_language::split_capture_draft(raw_text);
    let containing = draft
        .items
        .iter()
        .find(|item| item.start <= marker_start && marker_end <= item.end)?;
    let first_start = containing.lines.first().map(|line| line.raw.start)?;
    let anchor = capture_language::split_physical_lines(raw_text)
        .into_iter()
        .find(|line| line.start <= marker_start && marker_start <= line.end)?;
    if marker_end > anchor.end || anchor.start != first_start {
        return None;
    }
    let rest = raw_text.get(marker_end..anchor.end)?;
    if !rest.bytes().all(|byte| byte.is_ascii_whitespace())
        && !rest
            .as_bytes()
            .first()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return None;
    }
    Some(anchor.end)
}

/// Gate 4 plus the wire bytes: build D0 (the draft with `replacement`
/// applied) and D1 (D0 with the computed `insertion` at `insert_at`), then
/// run Bob's own parser over both. The lead applies only when the same item
/// retains its task/Pomodoro/incomplete mode, destinations, outstanding
/// needs, and other marker meanings, while the parsed body proves the lead
/// was inserted at that point and every original body word remains in order.
fn probe_lead(
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    candidate: &TaskTypeCandidate,
    text: &str,
    index: usize,
    options: &EditorParseOptions,
) -> Option<TaskTypeLead> {
    let marker_start = field.replacement.0;
    let marker_end = field.replacement.1;
    let head = raw_text.get(..marker_start)?;
    let tail = raw_text.get(marker_end..)?;
    let mut d0 = String::with_capacity(
        raw_text.len() + candidate.replacement.len() + text.len() + 2,
    );
    d0.push_str(head);
    d0.push_str(&candidate.replacement);
    d0.push_str(tail);
    let mut marker_len = candidate.replacement.len();
    if candidate.replacement.ends_with(' ') {
        marker_len -= 1;
    }
    let accepted_end = marker_start + marker_len;
    let (insert_at, insertion) = match d0.as_bytes().get(accepted_end) {
        Some(b' ') | Some(b'\t') => (accepted_end + 1, format!("{text} ")),
        _ => (accepted_end, format!(" {text} ")),
    };
    let mut d1 = String::with_capacity(d0.len() + insertion.len());
    d1.push_str(d0.get(..insert_at)?);
    d1.push_str(&insertion);
    d1.push_str(d0.get(insert_at..)?);
    let baseline = capture_language::parse_for_editor_with(&d0, options);
    let probed = capture_language::parse_for_editor_with(&d1, options);
    let before = baseline.items.iter().find(|item| item.index == index)?;
    let after = probed.items.iter().find(|item| item.index == index)?;
    if before.mode != after.mode
        || !matches!(
            after.mode,
            EditorMode::Task
                | EditorMode::PomodoroTask
                | EditorMode::Incomplete
        )
    {
        return None;
    }
    // A `%` directive on the item (`%t` template rows, `%c` clipboard reads,
    // `%n` notes, `%l` listens) means this is not a plain new task, even
    // when the mode still reports `Task`.
    if after
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::Directive)
    {
        return None;
    }
    if !after.spans.iter().any(|span| {
        span.kind == SpanKind::TaskType
            && span.start <= marker_start
            && accepted_end <= span.end
    }) {
        return None;
    }
    let prefix_words = body_words_before_marker(&d0, before, marker_start)?;
    let promoted_route = promoted_leading_route_token(
        &d0,
        &d1,
        before,
        after,
        marker_start,
        prefix_words,
    );
    if (before.route != after.route && promoted_route.is_none())
        || before.block_id != after.block_id
    {
        return None;
    }

    let before_codes: BTreeSet<&str> = before
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code != "type_marker_needs_task")
        .map(|diagnostic| diagnostic.code)
        .collect();
    if after.diagnostics.iter().any(|diagnostic| {
        diagnostic.code != "type_marker_needs_task"
            && !before_codes.contains(diagnostic.code)
    }) {
        return None;
    }

    let empty_title_exception = before.mode != EditorMode::Incomplete
        && before.needs.contains(&capture_language::Need::Task)
        && before
            .needs
            .iter()
            .filter(|need| **need != capture_language::Need::Task)
            .eq(after.needs.iter());
    if !empty_title_exception && before.needs != after.needs {
        return None;
    }
    if after.mode == EditorMode::Incomplete
        && !incomplete_destination_survives(&d0, &d1, before, after)
    {
        return None;
    }
    let before_markers = marker_meaning_signatures(&d0, before);
    let mut after_markers = marker_meaning_signatures(&d1, after);
    if let Some(route_token) = &promoted_route {
        let route_marker = after_markers.iter().position(|(kind, text)| {
            *kind == SpanKind::Route && text == route_token
        })?;
        after_markers.remove(route_marker);
    }
    if before_markers != after_markers {
        return None;
    }

    let before_words = before.body.split_whitespace().collect::<Vec<_>>();
    let after_words = after.body.split_whitespace().collect::<Vec<_>>();
    let lead_words = text.split_whitespace().collect::<Vec<_>>();
    if lead_words.is_empty() {
        return None;
    }
    let title_words = &before_words[prefix_words..];
    let clock_tag_prefix = !before_words[..prefix_words].is_empty()
        && before_words[..prefix_words].iter().all(|word| {
            word.eq_ignore_ascii_case("#off")
                || word.eq_ignore_ascii_case("#on")
        });
    if !title_words.is_empty()
        && title_words.iter().all(|word| word.starts_with('@'))
    {
        return None;
    }
    if !empty_title_exception
        && promoted_route.is_none()
        && !clock_tag_prefix
        && !contains_authored_title_word(title_words)
    {
        return None;
    }
    if before_words
        .get(prefix_words..prefix_words + lead_words.len())
        .is_some_and(|existing| words_equal_folded(existing, &lead_words))
    {
        return None;
    }
    let mut original_words = before_words.clone();
    let mut insertion_prefix = prefix_words;
    if let Some(route_token) = &promoted_route {
        let route_word = original_words[..insertion_prefix]
            .iter()
            .position(|word| *word == route_token.as_str())?;
        original_words.remove(route_word);
        insertion_prefix -= 1;
    }
    let mut expected_words =
        Vec::with_capacity(original_words.len() + lead_words.len());
    expected_words.extend_from_slice(&original_words[..insertion_prefix]);
    expected_words.extend_from_slice(&lead_words);
    expected_words.extend_from_slice(&original_words[insertion_prefix..]);
    if after_words != expected_words {
        return None;
    }
    // A newly typed title may clear the parser's empty-title need, but a
    // route-only suffix remains body text in D0 and may not be converted to
    // a destination by adding the lead. The body proof above rejects that
    // role change; this also keeps the exception limited to the lone need.
    if empty_title_exception
        && before
            .needs
            .iter()
            .any(|need| *need != capture_language::Need::Task)
    {
        return None;
    }

    let cursor_after = insert_at + insertion.len();
    Some(TaskTypeLead {
        text: text.to_string(),
        insert_at,
        insertion,
        cursor_after,
    })
}

fn words_equal_folded(left: &[&str], right: &[&str]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn contains_authored_title_word(words: &[&str]) -> bool {
    words.iter().any(|word| {
        !word.starts_with('@')
            && !matches!(word.to_ascii_lowercase().as_str(), "#off" | "#on")
    })
}

/// Count the body words that precede the type marker. This lets the probe
/// place the offered lead after transparent prefixes such as a route or a
/// clock tag, then compare the complete parsed body before and after.
fn body_words_before_marker(
    draft: &str,
    item: &EditorItemParse,
    marker_start: usize,
) -> Option<usize> {
    let body_words = item.body.split_whitespace().collect::<Vec<_>>();
    let mut count = 0;
    for token in capture_language::tokenize_with_spans(draft)
        .into_iter()
        .filter(|token| item.start <= token.start && token.end <= marker_start)
    {
        if body_words
            .get(count)
            .is_some_and(|word| *word == token.text)
        {
            count += 1;
            continue;
        }
        if item.spans.iter().any(|span| {
            span.start < token.end
                && token.start < span.end
                && span.kind != SpanKind::TaskType
        }) {
            continue;
        }
        return None;
    }
    Some(count)
}

/// A leading `@route` can be body text in the empty D0 draft and become the
/// same destination once the offered lead makes the new task explicit. Keep
/// that narrow parser transition transparent while requiring the route token
/// itself to be unchanged and to sit before the type marker.
fn promoted_leading_route_token(
    before_draft: &str,
    after_draft: &str,
    before: &EditorItemParse,
    after: &EditorItemParse,
    marker_start: usize,
    prefix_words: usize,
) -> Option<String> {
    if before.route.is_some() || prefix_words == 0 {
        return None;
    }
    let route = after.route.as_deref()?;
    let span = after.spans.iter().find(|span| {
        span.kind == SpanKind::Route
            && before.start <= span.start
            && span.end <= marker_start
    })?;
    let token = after_draft.get(span.start..span.end)?;
    let route_token = token.strip_prefix('@')?;
    if !route.eq_ignore_ascii_case(route_token)
        || !before
            .body
            .split_whitespace()
            .take(prefix_words)
            .any(|word| word == token)
        || !before_draft
            .get(before.start..span.start)?
            .bytes()
            .all(|byte| byte.is_ascii_whitespace())
        || !before_draft
            .get(span.end..marker_start)?
            .bytes()
            .all(|byte| byte.is_ascii_whitespace())
    {
        return None;
    }
    Some(token.to_string())
}

fn marker_meaning_signatures(
    draft: &str,
    item: &EditorItemParse,
) -> Vec<(SpanKind, String)> {
    item.spans
        .iter()
        .filter(|span| span.kind != SpanKind::TaskType)
        .map(|span| {
            (
                span.kind,
                draft
                    .get(span.start..span.end)
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

fn incomplete_destination_survives(
    before_draft: &str,
    after_draft: &str,
    before: &EditorItemParse,
    after: &EditorItemParse,
) -> bool {
    use capture_language::Need;

    if before.needs != after.needs
        || before.needs.is_empty()
        || before.needs.iter().any(|need| {
            !matches!(need, Need::Route | Need::BlockId | Need::PomodoroId)
        })
    {
        return false;
    }
    let trailing_destination = |draft: &str, item: &EditorItemParse| {
        let line_end = capture_language::split_physical_lines(draft)
            .into_iter()
            .find(|line| {
                line.start <= item.line_start && item.line_start <= line.end
            })
            .map_or_else(|| item.line_end.min(draft.len()), |line| line.end);
        let trailing_whitespace = |start: usize| {
            draft.get(start..line_end).is_some_and(|suffix| {
                suffix.bytes().all(|byte| byte.is_ascii_whitespace())
            })
        };
        let placeholder_text =
            |span: &&crate::native::capture_language::Span| {
                span.kind == SpanKind::InteractivePlaceholder
                    && draft
                        .get(span.start..span.end)
                        .is_some_and(|text| matches!(text, ":" | "^" | "@"))
            };
        let destination_spans = item.spans.iter().filter(|span| {
            matches!(
                span.kind,
                SpanKind::Route
                    | SpanKind::TaskBlockIdRoute
                    | SpanKind::TaskBlockId
                    | SpanKind::PomodoroRoute
                    | SpanKind::PomodoroBlockId
            )
        });
        let routed_destination = destination_spans.into_iter().any(|route| {
            trailing_whitespace(route.end)
                || item.spans.iter().filter(placeholder_text).any(
                    |placeholder| {
                        route.end <= placeholder.start
                            && draft
                                .get(route.end..placeholder.start)
                                .is_some_and(|gap| {
                                    gap.bytes()
                                        .all(|byte| byte.is_ascii_whitespace())
                                })
                            && trailing_whitespace(placeholder.end)
                    },
                )
        });
        let bare_route = item.needs.contains(&Need::Route)
            && item
                .spans
                .iter()
                .filter(placeholder_text)
                .any(|placeholder| {
                    draft.get(placeholder.start..placeholder.end) == Some("@")
                        && trailing_whitespace(placeholder.end)
                });
        routed_destination || bare_route
    };
    trailing_destination(before_draft, before)
        && trailing_destination(after_draft, after)
}

fn rows_in_empty_order(
    catalog: &Catalog,
    query: &str,
    accelerators: Option<&config::TypeAcceleratorsConfig>,
) -> Vec<TypeRow> {
    let mut rows = if let Some(configured) = catalog.configured_themes() {
        configured
            .iter()
            .map(|entry| TypeRow {
                name: entry.name.clone(),
                key: entry.key.clone(),
                origin: "configured",
                last_used: catalog
                    .get(&entry.key)
                    .map(|record| record.last_used.to_string()),
                days_used: catalog
                    .get(&entry.key)
                    .map(|record| record.days_used),
                hidden: catalog.is_hidden(&entry.key),
                accelerator: accelerators
                    .and_then(|config| {
                        config
                            .accelerators
                            .get(&normalize_component(&entry.key))
                    })
                    .and_then(|entry| entry.letter)
                    .filter(|_| !catalog.is_hidden(&entry.key)),
            })
            .collect::<Vec<_>>()
    } else {
        catalog
            .rank_for_menu("", &BTreeSet::new())
            .into_iter()
            .map(|record| {
                let key = normalize_component(&record.name);
                let hidden = catalog.is_hidden(&key);
                TypeRow {
                    key,
                    name: record.name,
                    origin: "history",
                    last_used: record.last_used.map(|date| date.to_string()),
                    days_used: record.days_used,
                    hidden,
                    accelerator: None,
                }
            })
            .collect()
    };
    if catalog.configured_themes().is_none() {
        rows.retain(|row| !catalog.is_inventory(&row.key));
    }
    rows.retain(|row| {
        !crate::native::reserved_tags::is_reserved_type_name(&row.name)
    });
    if query.is_empty() {
        rows.retain(|row| !row.hidden);
    } else {
        // Hidden rows remain eligible for exact lookup, as hiding affects
        // suggestions only and never typed use.
        rows.retain(|row| {
            !row.hidden || match_rank(&row.name, &row.key, query) == Some(0)
        });
    }
    rows
}

/// Teach `%o:<tag>` on the refused row for a typed `#<name>` that names a
/// catalog tag (`#hide`): the marker stays a type marker, and the row
/// carries the rewrite. The tag catalog is read only when such a row
/// exists.
fn attach_tag_rewrites(
    raw_text: &str,
    field: &crate::native::capture_language::CompletionField,
    candidates: &mut [TaskTypeCandidate],
) {
    let query_key = normalize_component(&field.query);
    if query_key.is_empty()
        || !candidates.iter().any(|candidate| {
            candidate.refused == Some("type_not_configured")
                && candidate.key == query_key
        })
    {
        return;
    }
    let task_tags = config::load_task_tags_config(&config::config_path());
    let Some(authored) = raw_text.get(field.replacement.0..field.replacement.1)
    else {
        return;
    };
    let Some((message, replacement)) = capture_language::edge_tag_teaching(
        authored,
        &field.query,
        &task_tags.catalog,
    ) else {
        return;
    };
    for candidate in candidates.iter_mut().filter(|candidate| {
        candidate.refused == Some("type_not_configured")
            && candidate.key == query_key
    }) {
        // Keep the separator a leading marker's row adds.
        let suffix = if candidate.replacement.ends_with(' ') {
            " "
        } else {
            ""
        };
        let text = format!("{replacement}{suffix}");
        candidate.rewrite = Some(TaskTypeRewrite {
            cursor_after: field.replacement.0 + text.len(),
            label: format!("use {replacement}"),
            replacement: text,
            message: message.clone(),
        });
    }
}

fn match_rank(name: &str, key: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let query_slug = selector_slug(query).to_ascii_lowercase();
    let query_key = normalize_component(query).to_ascii_lowercase();
    if query_slug.is_empty() && query_key.is_empty() {
        return None;
    }
    let name_slug = selector_slug(name).to_ascii_lowercase();
    let key = key.to_ascii_lowercase();
    if name_slug == query_slug || key == query_key {
        Some(0)
    } else if name_slug.starts_with(&query_slug) || key.starts_with(&query_key)
    {
        Some(1)
    } else if name_slug.contains(&query_slug) || key.contains(&query_key) {
        Some(2)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    name: String,
    key: String,
    origin: &'static str,
    last_used: Option<String>,
    days_used: Option<u32>,
    hidden: bool,
    similar_to: Vec<String>,
    typed_theme: Option<ThemeRef>,
    catalog: &Catalog,
    field: &crate::native::capture_language::CompletionField,
    raw_text: &str,
    leading: bool,
    subject: &'static str,
    current_key: Option<&str>,
    inherited_key: Option<&str>,
    inherited_label: Option<&str>,
    has_current_field: bool,
) -> TaskTypeCandidate {
    let key = normalize_component(&key);
    let current = current_key == Some(key.as_str());
    let inherited = inherited_key == Some(key.as_str());
    let effect = if inherited && has_current_field {
        // The selected type matches inheritance, so the task-field
        // exception should be absent (or be cleared on an existing task).
        TaskTypeEffect::Clear
    } else if inherited {
        // A new task, or an existing task without an explicit exception,
        // already gets this type through inheritance.
        TaskTypeEffect::Keep
    } else if subject == "existing" && has_current_field && current {
        TaskTypeEffect::Keep
    } else {
        TaskTypeEffect::Set
    };
    let mut replacement = replacement_for(&name, &key);
    let next_is_whitespace = raw_text
        .get(field.replacement.1..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(char::is_whitespace);
    if leading && !next_is_whitespace {
        replacement.push(' ');
    }
    let themes =
        vec![typed_theme.unwrap_or_else(|| catalog.theme_ref(&key, &name))];
    let refused = resolve_accepted_type_name(catalog, &name, false)
        .is_none()
        .then_some("type_not_configured");
    TaskTypeCandidate {
        cursor_after: field.replacement.0 + replacement.len(),
        replacement,
        accelerator: None,
        name,
        key,
        themes,
        origin,
        last_used,
        days_used,
        current,
        inherited,
        suggestion_label: inherited
            .then(|| inherited_label.map(str::to_string))
            .flatten(),
        effect,
        hidden,
        similar_to,
        refused,
        lead: None,
        rewrite: None,
    }
}
