//! Bob-proved unique-prefix expansion for capture completion rows.

use std::{collections::BTreeSet, path::Path};

use super::{
    candidates::{route_stem, scope_match_tier_lower, ScopeMatchTier},
    model::{
        AutoApply, AutoApplyPeel, Candidates, RouteCandidate,
        RouteCandidateKind,
    },
};
use crate::native::{
    capture_language::selector_slug,
    capture_language::{
        self, CompletionContext, CompletionField, EditorItemParse, EditorMode,
        EditorParseOptions, EqualsToken, Need, RouteScopeKind, SpanKind,
    },
    capture_pomodoros::{PomodoroScan, PomodoroState},
    plan_budget::normalize_component,
    pomodoro_themes::Catalog,
    task_tags::{TaskTagCatalog, TaskTagEntry},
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
                        && !crate::native::agent_tags::is_reserved_type_name(
                            prefix,
                        )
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
    // An exact agent request tag is task text, never a type prefix: `#agent`
    // must not expand into `#agents`. Shorter `a…` prefixes still expand.
    if context == CompletionContext::TaskType
        && crate::native::agent_tags::is_reserved_type_name(&field.query)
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

/// The configured `@<digit>` scope behind a scoped route menu, plus the
/// facts rule-B expansion proves against.
pub(super) struct RouteScopeExpansion<'a> {
    pub(super) bob_dir: &'a Path,
    /// The configured digit, as typed after `@`.
    pub(super) key: &'a str,
    pub(super) kind: RouteScopeKind,
    /// Every stem in the scope before the query filters anything, so a
    /// competitor the menu would not show still blocks expansion.
    pub(super) domain: &'a [String],
    /// `capture.route_scope_expand: unique`.
    pub(super) expand_unique: bool,
}

/// Route-scope sibling of [`decorate`] (rule B). Adds each scoped row's
/// `accelerator` and returns a proposal only when the typed query is a
/// word-boundary match (stem prefix or `_`/`-` segment prefix) of exactly
/// one stem in the scope's full domain and Bob's editor parser proves that
/// the row's replacement lands on that destination. The scope deliberately
/// changes the item's mode, so this proof replaces the type rule's
/// mode-equality check. Route scopes have no lead.
pub(super) fn decorate_route_scope(
    candidates: &mut Candidates,
    scope: &RouteScopeExpansion<'_>,
    context: CompletionContext,
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    editor_item: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> Option<AutoApply> {
    if !eligible_route_scope(context, scope)
        || !expandable_field(raw_text, cursor, field, true)
    {
        return None;
    }
    let Candidates::Route(rows) = candidates else {
        return None;
    };
    let domain = scope
        .domain
        .iter()
        .map(|stem| (stem.as_str(), stem.to_lowercase()))
        .collect::<Vec<_>>();
    let prove = |row: &RouteCandidate| {
        scope_destination_is_proved(
            raw_text,
            field.replacement,
            scope,
            row,
            editor_item,
            options,
        )
    };

    let mut context_proof = None;
    let proposal = scope_proposal(raw_text, cursor, field, scope, &domain)
        .and_then(|(stem, tier, query_lower)| {
            let index = rows.iter().position(|row| {
                scoped_row_kind(row.kind, scope.kind)
                    && route_stem(&row.route) == stem
            })?;
            let proved = prove(&rows[index]);
            context_proof = Some(proved);
            proved.then_some((index, stem, tier, query_lower))
        });

    // Accelerators prove uniqueness per row. Every row of one scope has the
    // same replacement shape (album `dir/`, prose `stem#`, or a bare stem)
    // and shares this item's context, and the scan that built the domain
    // already classified each stem, so one destination proof (the
    // proposal's, else the first hinted row's) stands for the menu. That
    // keeps a bare `@2` from reading every notebook per keystroke; the
    // proposal itself is always proved for its own row.
    for row in rows.iter_mut() {
        if !scoped_row_kind(row.kind, scope.kind) {
            continue;
        }
        let Some(accelerator) =
            shortest_scope_query(route_stem(&row.route), &domain)
        else {
            continue;
        };
        if !capture_language::is_route_token(&format!(
            "{}{accelerator}",
            scope.key
        )) {
            continue;
        }
        if *context_proof.get_or_insert_with(|| prove(row)) {
            row.accelerator = Some(accelerator);
        }
    }

    let (index, stem, tier, query_lower) = proposal?;
    let (peel_text, peel_cursor) = peel(raw_text, cursor, field.replacement)?;
    // A row with no continuation (a notebook or task-home row: the bare
    // stem is the whole destination) absorbs the stem letters the user
    // keeps typing, whether the query matched the stem's start or one of
    // its segments, so fast-typed `@4monitor` cannot leave
    // `@sase_monitoritor`. Album and prose rows continue into a menu whose
    // query those letters become.
    let overtype = rows[index]
        .continuation
        .is_none()
        .then(|| letters_after_match(stem, &query_lower, tier))
        .flatten();
    Some(AutoApply {
        index,
        peel: AutoApplyPeel {
            text: peel_text,
            cursor_after: peel_cursor,
        },
        overtype,
    })
}

/// Task-tag sibling of [`decorate`] for the TAGS menu (`task_tag`
/// context). Sets each row's `accelerator` (enabled rows only) and returns
/// a proposal
/// only when the typed name proves exactly one catalog tag (see
/// [`tag_target`]) and Bob's editor parser proves the row's replacement:
/// a nonempty, unquoted, unescaped query must end the token at the caret,
/// the target must be a listed, enabled row whose replacement changes the
/// draft, and the reparse must keep the item's mode, add no diagnostic,
/// leave no `task_tag` need, and name the target in a `task_tag` span.
/// Competitors are the whole catalog: unlisted built-ins and disabled rows
/// block uniqueness but are never the target. An exact name is already
/// complete, so it never proposes, even when only its case differs. Tags
/// have no lead and no trailing space; `overtype` carries the rest of the
/// name after the matched prefix or segment, so letters typed on absorb.
/// Uniqueness is catalog-only and the one reparse runs only for a
/// proposal, so the menu stays `O(|catalog|)` with no vault reads.
pub(super) fn decorate_task_tag(
    candidates: &mut Candidates,
    catalog: &TaskTagCatalog,
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    editor_item: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> Option<AutoApply> {
    if field.context != CompletionContext::TaskTag {
        return None;
    }
    let Candidates::TaskTag(rows) = candidates else {
        return None;
    };
    // Row accelerators are catalog facts, independent of the draft. A
    // disabled row can never be applied, so it carries no underline; its
    // claimed letter still blocks every other tag.
    for row in rows.iter_mut() {
        row.accelerator = if row.disabled_reason.is_some() {
            None
        } else {
            catalog
                .lookup(&row.name)
                .and_then(|entry| shortest_tag_query(catalog, entry))
        };
    }

    if cursor != field.replacement.1
        || !expandable_query(raw_text, cursor, field)
    {
        return None;
    }
    let query_lower = field.query.to_ascii_lowercase();
    let target = tag_target(catalog, &query_lower)?;
    if !target.listed || target.name.eq_ignore_ascii_case(&field.query) {
        return None;
    }
    let index = rows.iter().position(|row| row.name == target.name)?;
    let row = &rows[index];
    let original = raw_text.get(field.replacement.0..field.replacement.1)?;
    if row.disabled_reason.is_some()
        || row.replacement.is_empty()
        || row.replacement == original
        || !task_tag_lands(
            raw_text,
            field,
            catalog,
            target,
            &row.replacement,
            editor_item,
            options,
        )
    {
        return None;
    }
    let (peel_text, peel_cursor) = peel(raw_text, cursor, field.replacement)?;
    Some(AutoApply {
        index,
        peel: AutoApplyPeel {
            text: peel_text,
            cursor_after: peel_cursor,
        },
        overtype: tag_letters_after(&target.name, &query_lower),
    })
}

/// The one catalog tag `query_lower` (ASCII-lowercased) proves, asked over
/// the full catalog in order: a claimed accelerator letter wins outright,
/// even when its tag cannot be applied; else the one tag whose name starts
/// with the query; else, when no name starts with it, the one tag with a
/// `_`, `-`, or `/` segment that starts with it. Two name prefixes never
/// fall through to a segment match, and substrings prove nothing.
fn tag_target<'a>(
    catalog: &'a TaskTagCatalog,
    query_lower: &str,
) -> Option<&'a TaskTagEntry> {
    use super::task_tags::{tag_match, TagMatch};

    if query_lower.is_empty() {
        return None;
    }
    let matches = catalog
        .entries()
        .iter()
        .filter_map(|entry| {
            tag_match(entry, query_lower).map(|tier| (tier, entry))
        })
        .collect::<Vec<_>>();
    if let Some((_, claimant)) = matches
        .iter()
        .find(|(tier, _)| *tier == TagMatch::Accelerator)
    {
        return Some(*claimant);
    }
    let unique = |tiers: &[TagMatch]| {
        let mut found = matches.iter().filter(|(tier, _)| tiers.contains(tier));
        let first = found.next().map(|(_, entry)| *entry);
        (first, found.next().is_none())
    };
    match unique(&[TagMatch::Exact, TagMatch::Prefix]) {
        (Some(entry), true) => Some(entry),
        (Some(_), false) => None,
        (None, _) => match unique(&[TagMatch::Segment]) {
            (Some(entry), true) => Some(entry),
            _ => None,
        },
    }
}

/// A listed tag's row `accelerator`: its claimed letter, else the shortest
/// query that [`tag_target`] proves for it, trying the name's prefixes and
/// each segment's prefixes, shorter first, then the leftmost start. A query
/// equal to the whole name never counts, since an exact name does not
/// expand.
fn shortest_tag_query(
    catalog: &TaskTagCatalog,
    entry: &TaskTagEntry,
) -> Option<String> {
    if !entry.listed {
        return None;
    }
    if let Some(letter) = entry.accelerator {
        let query = letter.to_string();
        return tag_target(catalog, &query.to_ascii_lowercase())
            .is_some_and(|target| target.name == entry.name)
            .then_some(query);
    }
    let name_lower = entry.name.to_ascii_lowercase();
    let starts = std::iter::once(0)
        .chain(super::task_tags::segment_starts(&name_lower))
        .collect::<Vec<_>>();
    for length in 1..name_lower.len() {
        for start in &starts {
            let Some(query) = name_lower.get(*start..*start + length) else {
                continue;
            };
            if tag_target(catalog, query)
                .is_some_and(|target| target.name == entry.name)
            {
                return Some(query.to_string());
            }
        }
    }
    None
}

/// The rest of `name` after the place `query_lower` matched it: after the
/// name's start, else after the leftmost `_`/`-`/`/` segment that starts
/// with it (`p` on `agent_plan` leaves `lan`). `None` when nothing is left
/// or the query (a claimed letter inside a word) matched at no boundary.
fn tag_letters_after(name: &str, query_lower: &str) -> Option<String> {
    let name_lower = name.to_ascii_lowercase();
    let start = std::iter::once(0)
        .chain(super::task_tags::segment_starts(&name_lower))
        .find(|start| {
            name_lower
                .get(*start..)
                .is_some_and(|rest| rest.starts_with(query_lower))
        })?;
    let rest = name.get(start + query_lower.len()..)?;
    (!rest.is_empty()).then(|| rest.to_string())
}

/// The reparse proof for a tag proposal: applying `replacement` keeps the
/// item's mode, adds no diagnostic, leaves no `task_tag` need, and parses
/// the token's name as a `task_tag` span ending the replacement that
/// resolves to `target`.
fn task_tag_lands(
    before_text: &str,
    field: &CompletionField,
    catalog: &TaskTagCatalog,
    target: &TaskTagEntry,
    replacement: &str,
    supplied_before: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> bool {
    let Some(after_text) = splice(before_text, field.replacement, replacement)
    else {
        return false;
    };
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
    let after_parse =
        capture_language::parse_for_editor_with(&after_text, options);
    let Some(after_item) = after_parse
        .items
        .iter()
        .find(|item| item.index == before_item.index)
    else {
        return false;
    };
    if before_item.mode != after_item.mode
        || gained_diagnostic(before_item, after_item)
        || after_item.needs.contains(&Need::TaskTag)
    {
        return false;
    }
    let applied_end = field.replacement.0 + replacement.len();
    after_item.spans.iter().any(|span| {
        span.kind == SpanKind::TaskTag
            && span.start > field.replacement.0
            && span.end == applied_end
            && after_text
                .get(span.start..span.end)
                .and_then(|name| catalog.lookup(name))
                .is_some_and(|entry| entry.name == target.name)
    })
}

/// The unique domain stem the typed scope query selects, with its tier and
/// the lowercased query. The whole token must sit before the caret (`@1z`
/// with the caret after `z`); a bare digit or a caret inside the token
/// never expands.
fn scope_proposal<'a>(
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
    scope: &RouteScopeExpansion<'_>,
    domain: &[(&'a str, String)],
) -> Option<(&'a str, ScopeMatchTier, String)> {
    let typed = raw_text.get(field.replacement.0..field.replacement.1)?;
    if cursor != field.replacement.1 || typed != field.query {
        return None;
    }
    let query = field.query.strip_prefix(scope.key)?;
    if query.is_empty() {
        return None;
    }
    let query_lower = query.to_lowercase();
    let (stem, tier) = unique_scope_match(domain, &query_lower)?;
    Some((stem, tier, query_lower))
}

/// The letters of `stem` after the place `query_lower` matched it: after
/// the stem's start for an exact or prefix match, or after the leftmost
/// `_`/`-` segment that starts with the query for a segment match
/// (`mon` on `sase_monitor` leaves `itor`). `None` when nothing is left,
/// or when lowercasing changes the stem's length so positions would not
/// line up.
fn letters_after_match(
    stem: &str,
    query_lower: &str,
    tier: ScopeMatchTier,
) -> Option<String> {
    let stem_lower = stem.to_lowercase();
    if stem_lower.chars().count() != stem.chars().count() {
        return None;
    }
    let start = match tier {
        ScopeMatchTier::Exact | ScopeMatchTier::Prefix => 0,
        // A segment-tier query holds no separator, so the first segment
        // start whose text begins with it is the segment it matched.
        ScopeMatchTier::Segment => segment_starts(&stem_lower)
            .find(|start| stem_lower[*start..].starts_with(query_lower))?,
        ScopeMatchTier::Substring => return None,
    };
    let consumed =
        stem_lower[..start].chars().count() + query_lower.chars().count();
    let rest = stem.chars().skip(consumed).collect::<String>();
    (!rest.is_empty()).then_some(rest)
}

/// Byte offsets where `stem_lower` and each of its `_`/`-` segments begin.
fn segment_starts(stem_lower: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0)
        .chain(
            stem_lower
                .char_indices()
                .filter(|(_, ch)| matches!(ch, '_' | '-'))
                .map(|(index, ch)| index + ch.len_utf8()),
        )
        .filter(|start| *start < stem_lower.len())
}

/// Route scopes expand only in the `route` context, and only when the
/// vault opted in with `capture.route_scope_expand: unique`. This is a
/// separate predicate from the type rule's [`eligible_context`].
fn eligible_route_scope(
    context: CompletionContext,
    scope: &RouteScopeExpansion<'_>,
) -> bool {
    context == CompletionContext::Route && scope.expand_unique
}

/// Whether `row` is a destination kind `scope` can auto-apply. Task-home
/// scopes offer area, inbox, and project rows; which of those notes are in
/// the scope's domain was already decided by the candidate scan.
fn scoped_row_kind(row: RouteCandidateKind, scope: RouteScopeKind) -> bool {
    use RouteCandidateKind as Row;
    use RouteScopeKind as Scope;
    matches!(
        (scope, row),
        (Scope::Album, Row::Record)
            | (Scope::Notebook, Row::Notebook)
            | (Scope::Prose, Row::Prose)
            | (Scope::Leaf | Scope::Project, Row::Project)
            | (Scope::Root, Row::Area | Row::Inbox | Row::Project)
            | (Scope::Area, Row::Area | Row::Inbox)
    )
}

/// The one domain stem a nonempty lowercase query word-boundary matches,
/// with its tier. Substring-only rows never count; a second match makes
/// the query ambiguous, so an exact stem that also prefixes another stem
/// (`vim` and `vim_plugins`) never expands.
fn unique_scope_match<'a>(
    domain: &[(&'a str, String)],
    query_lower: &str,
) -> Option<(&'a str, ScopeMatchTier)> {
    if query_lower.is_empty() {
        return None;
    }
    let mut found = None;
    for (stem, stem_lower) in domain {
        let Some(tier) = scope_match_tier_lower(stem_lower, query_lower)
            .filter(|tier| tier.is_rule_b())
        else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        found = Some((*stem, tier));
    }
    found
}

/// Shortest query that uniquely selects `stem` under rule B. Candidates are
/// the stem's prefixes and each `_`/`-` segment's prefixes; shorter wins,
/// then a stem prefix, then the leftmost segment. Queries starting with a
/// digit are skipped because `@<digit><digit>` is not a scope.
fn shortest_scope_query(
    stem: &str,
    domain: &[(&str, String)],
) -> Option<String> {
    let stem_lower = stem.to_lowercase();
    let starts = segment_starts(&stem_lower).collect::<Vec<_>>();
    let longest = stem_lower.chars().count();
    for length in 1..=longest {
        for start in &starts {
            let Some(rest) = stem_lower.get(*start..) else {
                continue;
            };
            if *start > 0 && rest.starts_with(['_', '-']) {
                continue;
            }
            let query = rest.chars().take(length).collect::<String>();
            if query.chars().count() < length
                || query.starts_with(|ch: char| ch.is_ascii_digit())
            {
                continue;
            }
            if unique_scope_match(domain, &query)
                .is_some_and(|(unique, _)| unique == stem)
            {
                return Some(query);
            }
        }
    }
    None
}

/// A8 destination proof. The scope token at `range` (after its `@`) must
/// carry this scope's `route_scope` span. Reparsing with the row's
/// replacement applied must leave no `route_scope` on the item, resolve
/// its route to the selected row in that kind's form (an album
/// `record_route` on `dir/`, a notebook note route, a prose route plus
/// `#`, or a task home's plain `@stem` route), and gain no diagnostic and
/// no need beyond that destination's expected ones (a record title, a
/// notebook note, or a section; a task home expects nothing).
fn scope_destination_is_proved(
    before_text: &str,
    range: (usize, usize),
    scope: &RouteScopeExpansion<'_>,
    row: &RouteCandidate,
    supplied_before: Option<&EditorItemParse>,
    options: &EditorParseOptions<'_>,
) -> bool {
    let Some(original) = before_text.get(range.0..range.1) else {
        return false;
    };
    if row.replacement == original || !scoped_row_kind(row.kind, scope.kind) {
        return false;
    }
    let Some(marker_start) = range.0.checked_sub(1) else {
        return false;
    };
    if before_text.as_bytes().get(marker_start) != Some(&b'@') {
        return false;
    }
    let before_parse;
    let before_item = if let Some(item) = supplied_before {
        item
    } else {
        before_parse =
            capture_language::parse_for_editor_with(before_text, options);
        let Some(item) = before_parse
            .items
            .iter()
            .find(|item| item.start <= range.0 && range.1 <= item.end)
        else {
            return false;
        };
        item
    };
    let carries_scope = before_item.spans.iter().any(|span| {
        span.kind == SpanKind::RouteScope
            && span.start == marker_start
            && span.end == range.1
            && span.key.as_deref() == Some(scope.key)
    });
    if !carries_scope {
        return false;
    }
    let Some(after_text) = splice(before_text, range, &row.replacement) else {
        return false;
    };
    let applied_end = range.0 + row.replacement.len();
    // Reparse the way `capture-parse` would see the expanded draft: the
    // destination's own route policy comes from that draft, so only the one
    // selected album or notebook is read.
    let record_policy;
    let notebook_policy;
    let mut after_options = *options;
    match scope.kind {
        RouteScopeKind::Album => {
            record_policy =
                crate::native::capture_record::record_policy_for_rewrite_draft(
                    scope.bob_dir,
                    &after_text,
                );
            after_options.record_policy = Some(&record_policy);
        }
        RouteScopeKind::Notebook => {
            notebook_policy =
                crate::native::capture_notebooks::notebook_policy_for_draft(
                    scope.bob_dir,
                    &after_text,
                );
            after_options.notebook_policy = Some(&notebook_policy);
        }
        RouteScopeKind::Prose
        | RouteScopeKind::Leaf
        | RouteScopeKind::Root
        | RouteScopeKind::Project
        | RouteScopeKind::Area => {}
    }
    let after_parse =
        capture_language::parse_for_editor_with(&after_text, &after_options);
    let Some(after_item) = after_parse
        .items
        .iter()
        .find(|item| item.index == before_item.index)
    else {
        return false;
    };
    let stem = route_stem(&row.route);
    if after_item
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::RouteScope)
        || !after_item
            .route
            .as_deref()
            .is_some_and(|route| route.eq_ignore_ascii_case(stem))
    {
        return false;
    }
    let (lands, expected_needs): (bool, &[Need]) = match scope.kind {
        RouteScopeKind::Album => (
            after_item.mode == EditorMode::RecordNote
                && after_item.spans.iter().any(|span| {
                    span.kind == SpanKind::RecordRoute
                        && span.start == marker_start
                        && span.end == applied_end
                }),
            &[Need::RecordTitle],
        ),
        RouteScopeKind::Notebook => (
            after_item.mode == EditorMode::NotebookNote,
            &[Need::NotebookNote],
        ),
        RouteScopeKind::Prose => (
            row.replacement.ends_with('#')
                && after_text.as_bytes().get(applied_end.wrapping_sub(1))
                    == Some(&b'#')
                && after_item.spans.iter().any(|span| {
                    span.kind == SpanKind::Route
                        && span.start == marker_start
                        && span.end + 1 == applied_end
                })
                && after_item
                    .needs
                    .iter()
                    .any(|need| matches!(need, Need::Section | Need::ListItem)),
            &[Need::Section, Need::ListItem],
        ),
        // A task home is the bare stem: one plain route span over `@stem`
        // with nothing glued to it, in whatever mode the rest of the item
        // gives (a lone header pulls the note; a titled item files a task).
        RouteScopeKind::Leaf
        | RouteScopeKind::Root
        | RouteScopeKind::Project
        | RouteScopeKind::Area => (
            row.replacement == stem
                && after_item.spans.iter().any(|span| {
                    span.kind == SpanKind::Route
                        && span.start == marker_start
                        && span.end == applied_end
                }),
            &[],
        ),
    };
    if !lands
        || after_item.needs.iter().any(|need| {
            !before_item.needs.contains(need) && !expected_needs.contains(need)
        })
    {
        return false;
    }
    let before_codes = before_item
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect::<BTreeSet<_>>();
    after_item
        .diagnostics
        .iter()
        .all(|diagnostic| before_codes.contains(diagnostic.code))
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
                || (!crate::native::clock_tags::is_reserved_prefix(&prefix)
                    && !crate::native::agent_tags::is_reserved_type_name(
                        &prefix,
                    )))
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
