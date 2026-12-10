//! Bob-proved unique-prefix expansion for capture completion rows.

use std::collections::BTreeSet;

use super::model::{AutoApply, AutoApplyPeel, Candidates};
use crate::native::{
    capture_language::selector_slug,
    capture_language::{
        self, CompletionContext, CompletionField, EditorItemParse,
        EditorParseOptions, EqualsToken, SpanKind,
    },
    capture_pomodoros::{PomodoroScan, PomodoroState},
    plan_budget::normalize_component,
    pomodoro_themes::Catalog,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfiguredType {
    pub(super) name: String,
    pub(super) key: String,
    pub(super) hidden: bool,
    pub(super) accelerator: Option<char>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TodayName {
    name: String,
    key: String,
}

pub(super) fn configured_types(
    catalog: &Catalog,
    accelerators: &crate::native::config::TypeAcceleratorsConfig,
) -> Option<Vec<ConfiguredType>> {
    catalog.configured_themes().map(|types| {
        types
            .iter()
            .map(|theme| ConfiguredType {
                name: theme.name.clone(),
                key: normalize_component(&theme.key),
                hidden: catalog.is_hidden(&theme.key),
                accelerator: (!catalog.is_hidden(&theme.key))
                    .then(|| {
                        accelerators
                            .accelerators
                            .get(&normalize_component(&theme.key))
                            .and_then(|entry| entry.letter)
                    })
                    .flatten(),
            })
            .collect()
    })
}

/// The visible Today domain, independent of the current query. Running
/// sessions and `requires_name` utility rows do not compete with a type.
pub(super) fn today_names(
    scan: &PomodoroScan,
    next_up_line: Option<usize>,
) -> Vec<TodayName> {
    super::pomodoros::today_start_rows(scan, "", next_up_line)
        .into_iter()
        .filter(|row| {
            !row.requires_name
                && !(row.state == PomodoroState::Open
                    && row.time_range.is_some())
        })
        .filter_map(|row| {
            let name = row.name?;
            Some(TodayName {
                key: normalize_component(&name),
                name,
            })
        })
        .collect()
}

/// Adds row accelerators and returns a top-level proposal only when the
/// current query uniquely selects a visible configured type and Bob's editor
/// parser accepts the candidate replacement without changing item mode or
/// adding a diagnostic.
pub(super) fn decorate(
    candidates: &mut Candidates,
    configured: Option<&[ConfiguredType]>,
    today: &[TodayName],
    context: CompletionContext,
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    editor_item: Option<&EditorItemParse>,
    editor_options: &EditorParseOptions<'_>,
) -> Option<AutoApply> {
    let configured = configured?;
    if !eligible_context(context)
        || !expandable_field(raw_text, cursor, field, true)
    {
        return None;
    }

    match candidates {
        Candidates::TaskType(rows)
            if context == CompletionContext::TaskType =>
        {
            for row in rows {
                let Some(target) = configured.iter().find(|candidate| {
                    candidate.key == normalize_component(&row.key)
                }) else {
                    continue;
                };
                if target.hidden
                    || row.hidden
                    || row.refused.is_some()
                    || row.origin != "configured"
                {
                    continue;
                }
                let prefix = target
                    .accelerator
                    .map(|letter| letter.to_string())
                    .filter(|letter| {
                        accelerator_is_safe(
                            raw_text,
                            field,
                            context,
                            target,
                            letter,
                            &row.replacement,
                            editor_options,
                        )
                    })
                    .or_else(|| {
                        shortest_prefix(target, configured, &[], context)
                    });
                if let Some(prefix) = prefix.filter(|prefix| {
                    !crate::native::clock_tags::is_reserved_prefix(prefix)
                }) && accelerator_is_safe(
                    raw_text,
                    field,
                    context,
                    target,
                    &prefix,
                    &row.replacement,
                    editor_options,
                ) {
                    row.accelerator = Some(prefix);
                }
            }
        }
        Candidates::PomodoroName(rows)
            if matches!(
                context,
                CompletionContext::PomodoroStartName
                    | CompletionContext::PomodoroPastName
            ) =>
        {
            for row in rows {
                let Some(name) = row.name.as_deref() else {
                    continue;
                };
                let Some(target) = configured.iter().find(|candidate| {
                    candidate.key == normalize_component(name)
                }) else {
                    continue;
                };
                if target.hidden
                    || row.hidden
                    || row.requires_name
                    || (row.state == PomodoroState::Open
                        && row.time_range.is_some())
                {
                    continue;
                }
                let prefix = target
                    .accelerator
                    .map(|letter| letter.to_string())
                    .filter(|letter| {
                        accelerator_is_safe(
                            raw_text,
                            field,
                            context,
                            target,
                            letter,
                            &row.replacement,
                            editor_options,
                        )
                    })
                    .or_else(|| {
                        shortest_prefix(target, configured, today, context)
                    });
                if let Some(prefix) = prefix
                    && accelerator_is_safe(
                        raw_text,
                        field,
                        context,
                        target,
                        &prefix,
                        &row.replacement,
                        editor_options,
                    )
                {
                    row.accelerator = Some(prefix);
                }
            }
        }
        _ => return None,
    }

    if !expandable_query(raw_text, cursor, field) {
        return None;
    }
    let claimed = accelerator_target(configured, &field.query);
    let target = claimed.or_else(|| unique_type(configured, &field.query))?;
    if claimed.is_none()
        && context == CompletionContext::TaskType
        && crate::native::clock_tags::is_reserved_prefix(&field.query)
    {
        return None;
    }
    if claimed.is_none()
        && is_pomodoro_context(context)
        && today.iter().any(|today_name| {
            today_name.key != target.key
                && name_has_prefix(
                    &today_name.name,
                    &today_name.key,
                    &field.query,
                )
        })
    {
        return None;
    }

    let index = candidate_index(candidates, context, target)?;
    let replacement = candidate_replacement(candidates, context, index)?;
    if !replacement_is_safe(
        raw_text,
        field,
        context,
        target,
        replacement,
        editor_item,
        editor_options,
    ) {
        return None;
    }
    let (peel_text, peel_cursor) = peel(raw_text, cursor, field.replacement)?;
    let overtype = if context == CompletionContext::TaskType {
        None
    } else {
        overtype_suffix(target, &field.query)
    };
    Some(AutoApply {
        index,
        peel: AutoApplyPeel {
            text: peel_text,
            cursor_after: peel_cursor,
        },
        overtype,
    })
}

fn eligible_context(context: CompletionContext) -> bool {
    matches!(
        context,
        CompletionContext::TaskType
            | CompletionContext::PomodoroStartName
            | CompletionContext::PomodoroPastName
    )
}

fn replacement_is_safe(
    raw_text: &str,
    field: &CompletionField,
    context: CompletionContext,
    target: &ConfiguredType,
    replacement: &str,
    supplied_before: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> bool {
    let Some(original) = raw_text.get(field.replacement.0..field.replacement.1)
    else {
        return false;
    };
    if replacement == original {
        return false;
    }
    let Some(expanded) = splice(raw_text, field.replacement, replacement)
    else {
        return false;
    };
    reparse_matches(
        raw_text,
        &expanded,
        field,
        context,
        target,
        replacement,
        supplied_before,
        options,
    )
}

fn accelerator_is_safe(
    raw_text: &str,
    field: &CompletionField,
    context: CompletionContext,
    target: &ConfiguredType,
    prefix: &str,
    replacement: &str,
    options: &EditorParseOptions<'_>,
) -> bool {
    let Some(current) = raw_text.get(field.replacement.0..field.replacement.1)
    else {
        return false;
    };
    let sigil =
        if context == CompletionContext::TaskType || current.starts_with('#') {
            "#"
        } else {
            ""
        };
    let typed = format!("{sigil}{prefix}");
    let Some(hypothetical_text) = splice(raw_text, field.replacement, &typed)
    else {
        return false;
    };
    let mut hypothetical_field = field.clone();
    hypothetical_field.query = prefix.to_string();
    hypothetical_field.replacement =
        (field.replacement.0, field.replacement.0 + typed.len());
    replacement_is_safe(
        &hypothetical_text,
        &hypothetical_field,
        context,
        target,
        replacement,
        None,
        options,
    )
}

fn shortest_prefix(
    target: &ConfiguredType,
    configured: &[ConfiguredType],
    today: &[TodayName],
    context: CompletionContext,
) -> Option<String> {
    let slug = selector_slug(&target.name);
    let mut prefix = String::new();
    for character in slug.chars() {
        prefix.push(character);
        if unique_type(configured, &prefix)
            .is_some_and(|unique| unique.key == target.key)
            && (context != CompletionContext::TaskType
                || !crate::native::clock_tags::is_reserved_prefix(&prefix))
            && !claimed_by_other(configured, target, &prefix)
            && (!is_pomodoro_context(context)
                || !today.iter().any(|today_name| {
                    today_name.key != target.key
                        && name_has_prefix(
                            &today_name.name,
                            &today_name.key,
                            &prefix,
                        )
                }))
        {
            return Some(prefix);
        }
    }
    None
}

fn accelerator_target<'a>(
    configured: &'a [ConfiguredType],
    query: &str,
) -> Option<&'a ConfiguredType> {
    if query.len() != 1 || !query.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let letter = query.as_bytes()[0].to_ascii_lowercase() as char;
    configured.iter().find(|candidate| {
        !candidate.hidden && candidate.accelerator == Some(letter)
    })
}

fn claimed_by_other(
    configured: &[ConfiguredType],
    target: &ConfiguredType,
    prefix: &str,
) -> bool {
    if prefix.len() != 1 {
        return false;
    }
    let letter = prefix.as_bytes()[0].to_ascii_lowercase() as char;
    configured.iter().any(|candidate| {
        !candidate.hidden
            && candidate.key != target.key
            && candidate.accelerator == Some(letter)
    })
}

fn unique_type<'a>(
    configured: &'a [ConfiguredType],
    query: &str,
) -> Option<&'a ConfiguredType> {
    if selector_slug(query).is_empty()
        || normalize_component(query).is_empty()
        || query.contains('+')
    {
        return None;
    }
    let mut matches = configured.iter().filter(|candidate| {
        name_has_prefix(&candidate.name, &candidate.key, query)
    });
    let target = matches.next()?;
    matches
        .next()
        .is_none()
        .then_some(target)
        .filter(|target| !target.hidden)
}

fn name_has_prefix(name: &str, key: &str, query: &str) -> bool {
    let query_slug = selector_slug(query);
    let query_key = normalize_component(query);
    (!query_slug.is_empty() && selector_slug(name).starts_with(&query_slug))
        || (!query_key.is_empty()
            && normalize_component(key).starts_with(&query_key))
}

fn expandable_field(
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    allow_empty: bool,
) -> bool {
    if (!allow_empty && field.query.is_empty())
        || field.query.contains('+')
        || field.query.chars().any(char::is_whitespace)
        || cursor < field.replacement.0
        || cursor > field.replacement.1
    {
        return false;
    }
    let Some(span) = raw_text.get(field.replacement.0..field.replacement.1)
    else {
        return false;
    };
    !span.contains(['"', '“', '”', '\\'])
        && (allow_empty
            || (!selector_slug(&field.query).is_empty()
                && !normalize_component(&field.query).is_empty()))
}

fn expandable_query(
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
) -> bool {
    expandable_field(raw_text, cursor, field, false)
}

fn overtype_suffix(target: &ConfiguredType, query: &str) -> Option<String> {
    let target_slug = selector_slug(&target.name);
    let query_slug = selector_slug(query);
    if let Some(suffix) = target_slug.strip_prefix(&query_slug) {
        return Some(suffix.to_string());
    }
    normalize_component(&target.key)
        .strip_prefix(&normalize_component(query))
        .map(str::to_string)
}

fn candidate_index(
    candidates: &Candidates,
    context: CompletionContext,
    target: &ConfiguredType,
) -> Option<usize> {
    match (context, candidates) {
        (CompletionContext::TaskType, Candidates::TaskType(rows)) => {
            rows.iter().position(|row| {
                row.origin == "configured"
                    && normalize_component(&row.key) == target.key
                    && !row.hidden
                    && row.refused.is_none()
            })
        }
        (
            CompletionContext::PomodoroStartName
            | CompletionContext::PomodoroPastName,
            Candidates::PomodoroName(rows),
        ) => rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                !row.requires_name
                    && !row.hidden
                    && !(row.state == PomodoroState::Open
                        && row.time_range.is_some())
                    && row.name.as_deref().is_some_and(|name| {
                        normalize_component(name) == target.key
                    })
            })
            .min_by_key(|(_, row)| {
                if row.pomodoro_ref.is_some() && row.origin.is_none() {
                    0
                } else if row.origin == Some("history") {
                    1
                } else {
                    2
                }
            })
            .map(|(index, _)| index),
        _ => None,
    }
}

fn candidate_replacement(
    candidates: &Candidates,
    context: CompletionContext,
    index: usize,
) -> Option<&str> {
    match (context, candidates) {
        (CompletionContext::TaskType, Candidates::TaskType(rows)) => {
            rows.get(index).map(|row| row.replacement.as_str())
        }
        (
            CompletionContext::PomodoroStartName
            | CompletionContext::PomodoroPastName,
            Candidates::PomodoroName(rows),
        ) => rows.get(index).map(|row| row.replacement.as_str()),
        _ => None,
    }
}

fn reparse_matches(
    before_text: &str,
    after_text: &str,
    field: &CompletionField,
    context: CompletionContext,
    target: &ConfiguredType,
    replacement: &str,
    supplied_before: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> bool {
    let before_parse;
    let before_item = if let Some(item) = supplied_before {
        item
    } else {
        before_parse =
            capture_language::parse_for_editor_with(before_text, options);
        let Some(item) = before_parse.items.iter().find(|item| {
            item.start <= field.replacement.0 && field.replacement.1 <= item.end
        }) else {
            return false;
        };
        item
    };
    let applied_end = field.replacement.0 + replacement.len();
    let after_parse =
        capture_language::parse_for_editor_with(after_text, options);
    let Some(after_item) = after_parse
        .items
        .iter()
        .find(|item| item.index == before_item.index)
    else {
        return false;
    };
    if before_item.mode != after_item.mode
        || gained_diagnostic(before_item, after_item)
    {
        return false;
    }
    match context {
        CompletionContext::TaskType => {
            let marker_end = replacement.trim_end().len() + field.replacement.0;
            let Some(span) = after_item.spans.iter().find(|span| {
                span.kind == SpanKind::TaskType
                    && span.start <= field.replacement.0
                    && marker_end <= span.end
            }) else {
                return false;
            };
            after_text
                .get(span.start..span.end)
                .is_some_and(|text| text == replacement.trim_end())
                && !target.key.is_empty()
        }
        CompletionContext::PomodoroStartName
        | CompletionContext::PomodoroPastName => {
            let has_name_span = after_item.spans.iter().any(|span| {
                span.kind == SpanKind::PomodoroName
                    && span.start >= field.replacement.0
                    && span.end <= applied_end
            });
            if !has_name_span {
                return false;
            }
            let parsed_name = match context {
                CompletionContext::PomodoroStartName => {
                    let Some(token_start) = after_text
                        .get(..field.replacement.0)
                        .and_then(|prefix| prefix.rfind('='))
                    else {
                        return false;
                    };
                    let Some(token) = after_text.get(token_start..) else {
                        return false;
                    };
                    match capture_language::session_equals_token(token) {
                        Some(EqualsToken::Start {
                            name: Some(name), ..
                        }) => Some(name),
                        _ => None,
                    }
                }
                CompletionContext::PomodoroPastName => after_item
                    .pomodoro_past
                    .as_ref()
                    .and_then(|past| past.name.clone()),
                _ => None,
            };
            parsed_name
                .as_deref()
                .is_some_and(|name| normalize_component(name) == target.key)
        }
        _ => false,
    }
}

fn gained_diagnostic(
    before: &EditorItemParse,
    after: &EditorItemParse,
) -> bool {
    let before_codes = before
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect::<BTreeSet<_>>();
    after
        .diagnostics
        .iter()
        .any(|diagnostic| !before_codes.contains(diagnostic.code))
}

fn splice(
    raw_text: &str,
    range: (usize, usize),
    replacement: &str,
) -> Option<String> {
    if range.0 > range.1 || range.1 > raw_text.len() {
        return None;
    }
    let mut expanded = String::with_capacity(
        raw_text.len() - (range.1 - range.0) + replacement.len(),
    );
    expanded.push_str(raw_text.get(..range.0)?);
    expanded.push_str(replacement);
    expanded.push_str(raw_text.get(range.1..)?);
    Some(expanded)
}

fn peel(
    raw_text: &str,
    cursor: usize,
    range: (usize, usize),
) -> Option<(String, usize)> {
    let prefix = raw_text.get(range.0..cursor)?;
    let suffix = raw_text.get(cursor..range.1)?;
    let mut restored_prefix = prefix.to_string();
    restored_prefix.pop()?;
    let cursor_after = range.0 + restored_prefix.len();
    restored_prefix.push_str(suffix);
    Some((restored_prefix, cursor_after))
}

fn is_pomodoro_context(context: CompletionContext) -> bool {
    matches!(
        context,
        CompletionContext::PomodoroStartName
            | CompletionContext::PomodoroPastName
    )
}
