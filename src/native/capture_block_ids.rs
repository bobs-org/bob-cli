//! Block-ID completion contract for `capture-complete`.
//!
//! Additive `block_id` object (intent, marker range, body, allowed-character
//! rule, used IDs, suggestions) backing the Block ID Picker. Bob stays the
//! only authority for grammar, candidates, intent, used IDs, and suggestions.

pub(crate) mod note_ids;
mod occurrence;

pub(crate) use occurrence::{
    is_minted_occurrence_id, mint_for_task_line, mint_occurrence_block_id,
};

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use super::{
    capture, capture_caret_goto,
    capture_language::{
        caret_browse_route_at, edit_range_before_tail, editor_item_at,
        parse_for_editor, project_task_block_id_detail,
        row_ids::{ClaimedLine, RowIdPrompt},
        CompletionContext,
    },
    collect_done::{self, partner_ids_on_disk},
    note_tasks,
    task_move::transplant::live_block_id_rows,
};

/// Regex matching exactly one allowed block-ID character, for both `:` and
/// `^`. Mirrors [`collect_done::is_block_id_byte`]: ASCII letters, digits,
/// and `-`.
pub(crate) const BLOCK_ID_ALLOWED_CHARACTER: &str = "[A-Za-z0-9-]";
/// Human wording from the block-ID validator errors.
pub(crate) const BLOCK_ID_ALLOWED_DESCRIPTION: &str = "A-Z, a-z, 0-9 or '-'";

/// Which thing the person can mean on the right-hand side of `@route:`/`@route^`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BlockIdIntent {
    Link,
    New,
    ProjectNote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BlockIdMarkerRange {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BlockIdSplice {
    pub(crate) range: BlockIdMarkerRange,
    pub(crate) before: String,
    pub(crate) after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UsedBlockId {
    pub(crate) id: String,
    pub(crate) line: usize,
    pub(crate) task: bool,
    pub(crate) status_symbol: Option<char>,
    pub(crate) status_name: Option<String>,
    pub(crate) text: String,
}

/// Additive top-level `block_id` object, present exactly when the context is
/// `pomodoro_block_id`, `task_block_id`, or `project_task_block_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BlockIdField {
    pub(crate) route: String,
    pub(crate) relative_target: String,
    pub(crate) note_exists: bool,
    pub(crate) marker: String,
    pub(crate) marker_range: BlockIdMarkerRange,
    pub(crate) intent: BlockIdIntent,
    /// Additive notebook marker: `"notebook"` for `@nb^` and
    /// `@nb#section^` fields. Absent for ordinary task fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) destination_kind: Option<&'static str>,
    pub(crate) body: String,
    pub(crate) allowed_character: String,
    pub(crate) allowed_description: String,
    pub(crate) suggestions: Vec<String>,
    pub(crate) used: Vec<UsedBlockId>,
    /// Additive scoped-browse Go rows for a whole-draft `@route^` /
    /// `@route^partial`. Omitted for every other draft, so
    /// old Mac apps keep today's composer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) goto: Option<capture_caret_goto::CaretBrowse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) owner_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) splice: Option<BlockIdSplice>,
}

pub(crate) struct BlockIdRequest<'a> {
    pub(crate) route: &'a str,
    pub(crate) replacement: (usize, usize),
    pub(crate) context: CompletionContext,
}

/// Whether `byte` is allowed in a block ID for either marker. Mirrors
/// [`collect_done::is_block_id_byte`] so the contract can never drift from
/// the validator again.
pub(crate) fn is_block_id_byte(byte: u8) -> bool {
    collect_done::is_block_id_byte(byte)
}

pub(crate) fn allowed_rule_for_marker(
    _marker: char,
) -> (&'static str, &'static str) {
    (BLOCK_ID_ALLOWED_CHARACTER, BLOCK_ID_ALLOWED_DESCRIPTION)
}

pub(crate) fn is_valid_block_id(_marker: char, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    id.bytes().all(is_block_id_byte)
}

/// Build the additive `block_id` object for a `pomodoro_block_id`,
/// `task_block_id`, or `project_task_block_id` field (see the
/// `project_task_block_id` builder below). Reads the routed note (missing is
/// not an error).
#[allow(dead_code)]
pub(crate) fn build_block_id_field(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
    request: &BlockIdRequest<'_>,
) -> BlockIdField {
    build_block_id_field_with_notebooks(
        bob_dir, raw_text, cursor, request, None,
    )
}

/// Notebook-aware builder: `notebook_policy` is the already-built draft
/// policy, so draft-created notebooks are recognized without writing
/// files during completion.
pub(crate) fn build_block_id_field_with_notebooks(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
    request: &BlockIdRequest<'_>,
    notebook_policy: Option<
        &crate::native::capture_language::notebook::NotebookRoutePolicy,
    >,
) -> BlockIdField {
    if request.context == CompletionContext::ProjectTaskBlockId {
        return build_project_task_block_id_field(
            bob_dir, raw_text, cursor, request,
        );
    }
    let marker = match request.context {
        CompletionContext::PomodoroBlockId => ':',
        _ => '^',
    };
    let route = request.route.to_ascii_lowercase();
    let relative_target = capture::route_label(&route);
    let (allowed_character, allowed_description) =
        allowed_rule_for_marker(marker);
    let marker_range = marker_token_range(raw_text, request.replacement);
    // Either sealed separator carries the project-note intent (an `@`
    // seal after the replacement). A `+` after a `:` block ID is the
    // retired project-note form, which offers no completion.
    let project_note = raw_text
        .get(request.replacement.1..)
        .is_some_and(|rest| rest.starts_with('@'));
    let intent = if project_note {
        BlockIdIntent::ProjectNote
    } else if marker == '^' {
        BlockIdIntent::New
    } else {
        detect_colon_intent(raw_text, cursor, request)
    };
    // Notebook-aware body: the already-built policy parses the draft with
    // notebook routes claimed, so a notebook note's text arrives without
    // route, section, or directive syntax.
    let body = notebook_policy
        .map(|policy| {
            crate::native::capture_language::editor_item_at_with(
                raw_text,
                cursor,
                &crate::native::capture_language::EditorParseOptions {
                    url_routing: None,
                    has_global_destination: false,
                    record_policy: None,
                    question_policy: None,
                    notebook_policy: Some(policy),
                    known_drawer_keys: None,
                    global_route: None,
                    priority_level_count: None,
                    route_scopes: None,
                    task_tags: None,
                    agents: None,
                    sase_blocks: true,
                },
            )
            .map(|item| item.body)
            .unwrap_or_default()
        })
        .unwrap_or_else(|| {
            editor_item_at(raw_text, cursor)
                .map(|item| item.body)
                .unwrap_or_default()
        });

    let target = bob_dir.join(&relative_target);
    let contents = std::fs::read_to_string(&target).ok();
    // Draft-created notebooks count as existing for completion without
    // writing files: the policy already knows their staged routes.
    let policy_hit = notebook_policy.is_some_and(|policy| {
        // `lookup` needs an item start; the cursor sits inside the item,
        // so any start at or before the cursor sees staged creates.
        !matches!(
            policy.lookup(&route, cursor.saturating_sub(1)),
            crate::native::capture_language::notebook::NotebookRouteLookup::Miss
        )
    });
    let note_exists = contents.is_some() || policy_hit;
    let mut used = Vec::new();
    if note_exists
        && intent != BlockIdIntent::ProjectNote
        && let Some(contents) = &contents
    {
        let settings = note_tasks::read_settings(bob_dir);
        used = collect_used(contents, &settings);
    }
    let used_ids: Vec<String> =
        used.iter().map(|entry| entry.id.clone()).collect();
    let suggestions = if !note_exists
        || body.is_empty()
        || matches!(intent, BlockIdIntent::Link)
    {
        Vec::new()
    } else {
        let mut taken = used_ids;
        taken.extend(contents.iter().flat_map(|contents| {
            partner_ids_on_disk(bob_dir, Path::new(&relative_target), contents)
        }));
        suggest_ids(&body, marker, &taken)
    };
    // `used` is `[]` for `project_note` intent.
    let used = if intent == BlockIdIntent::ProjectNote {
        Vec::new()
    } else {
        used
    };
    // Additive notebook marker for `@nb^` and `@nb#section^`; absent for
    // ordinary task fields and the sealed project-note intent.
    let destination_kind = (!matches!(intent, BlockIdIntent::ProjectNote)
        && is_notebook_route(bob_dir, &route, notebook_policy))
    .then_some("notebook");

    // Additive scoped-browse Go rows: on a `^` marker with new intent, a
    // whole-draft `@route^` / `@route^partial` (no body at either edge,
    // per the shared caret-address claim) gains `goto`. Every other
    // draft keeps `goto` omitted, byte for byte.
    let goto = (marker == '^' && intent == BlockIdIntent::New)
        .then(|| caret_browse_route_at(raw_text, cursor))
        .flatten()
        .map(|claimed_route| {
            capture_caret_goto::browse(bob_dir, &claimed_route)
        });

    BlockIdField {
        route,
        relative_target,
        note_exists,
        marker: marker.to_string(),
        marker_range,
        intent,
        destination_kind,
        body,
        allowed_character: allowed_character.to_string(),
        allowed_description: allowed_description.to_string(),
        suggestions,
        used,
        goto,
        owner_line: None,
        splice: None,
    }
}

fn is_notebook_route(
    bob_dir: &Path,
    route: &str,
    notebook_policy: Option<
        &crate::native::capture_language::notebook::NotebookRoutePolicy,
    >,
) -> bool {
    if let Some(policy) = notebook_policy
        && !matches!(
            policy.lookup(route, usize::MAX),
            crate::native::capture_language::notebook::NotebookRouteLookup::Miss
        )
    {
        return true;
    }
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

/// Build the `block_id` object that names one nested row. The ID goes in
/// place on the row's own line, its suggestions come from the row's words,
/// and `used` is every ID of the note plus every other one the draft adds.
pub(crate) fn build_row_block_id_field(
    bob_dir: &Path,
    prompt: RowIdPrompt,
) -> BlockIdField {
    let relative_target = capture::route_label(&prompt.note);
    let mut written = note_ids::used_in_notes(
        bob_dir,
        std::slice::from_ref(&relative_target),
    );
    let in_note = written.remove(&relative_target);
    let note_exists = in_note.is_some();
    let note_ids::NoteIds {
        mut used,
        in_use: mut taken,
    } = in_note.unwrap_or_default();
    for claim in prompt.drafted {
        if taken.contains(&claim.id) {
            continue;
        }
        taken.claim(&claim.id);
        used.push(UsedBlockId {
            task: claim.names == ClaimedLine::Task,
            id: claim.id,
            line: claim.line,
            status_symbol: None,
            status_name: None,
            text: claim.text,
        });
    }
    let taken: HashSet<&str> = taken.folded_ids().collect();
    let suggestions = if prompt.words.is_empty() {
        Vec::new()
    } else {
        suggest_ids_with_used(&prompt.words, '^', &taken)
    };
    let (start, end) = prompt.range;
    let (allowed_character, allowed_description) = allowed_rule_for_marker('^');
    BlockIdField {
        route: prompt.note,
        relative_target,
        note_exists,
        marker: "^".to_string(),
        marker_range: BlockIdMarkerRange { start, end },
        intent: BlockIdIntent::New,
        destination_kind: None,
        body: prompt.words,
        allowed_character: allowed_character.to_string(),
        allowed_description: allowed_description.to_string(),
        suggestions,
        used,
        goto: None,
        owner_line: Some(prompt.line),
        splice: Some(BlockIdSplice {
            range: BlockIdMarkerRange {
                start: start + 1,
                end,
            },
            before: String::new(),
            after: String::new(),
        }),
    }
}

/// Build the additive `block_id` object for a `project_task_block_id`
/// field: a trailing ` :id` / ` ^id` on a project-note task bullet. Intent
/// is always `new`. The routed note is never read beyond setting
/// `note_exists` for the project note itself; `used` is `prj` plus every
/// other accepted task ID already typed in the item.
fn build_project_task_block_id_field(
    bob_dir: &Path,
    raw_text: &str,
    cursor: usize,
    request: &BlockIdRequest<'_>,
) -> BlockIdField {
    let Some(detail) =
        project_task_block_id_detail(raw_text, cursor, request.replacement)
    else {
        return BlockIdField {
            route: request.route.to_string(),
            relative_target: format!("{}.md", request.route),
            note_exists: false,
            marker: "^".to_string(),
            marker_range: BlockIdMarkerRange {
                start: request.replacement.0,
                end: request.replacement.1,
            },
            intent: BlockIdIntent::New,
            destination_kind: None,
            body: String::new(),
            allowed_character: BLOCK_ID_ALLOWED_CHARACTER.to_string(),
            allowed_description: BLOCK_ID_ALLOWED_DESCRIPTION.to_string(),
            suggestions: Vec::new(),
            used: Vec::new(),
            goto: None,
            owner_line: None,
            splice: None,
        };
    };
    let (allowed_character, allowed_description) =
        allowed_rule_for_marker(detail.marker);
    let relative_target = capture::route_label(&detail.stem);
    let target = bob_dir.join(&relative_target);
    let contents = std::fs::read_to_string(&target).ok();
    let note_exists = contents.is_some();
    let mut used = if detail.is_list {
        contents
            .as_deref()
            .map(|contents| {
                collect_used(contents, &note_tasks::read_settings(bob_dir))
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut seen: HashSet<String> =
        used.iter().map(|entry| entry.id.clone()).collect();
    for entry in detail.used {
        if seen.insert(entry.id.clone()) {
            used.push(UsedBlockId {
                id: entry.id,
                line: entry.line,
                task: entry.task,
                status_symbol: entry.status_symbol,
                status_name: entry.status_name,
                text: entry.text,
            });
        }
    }
    let used_ids: Vec<String> =
        used.iter().map(|entry| entry.id.clone()).collect();
    let mut suggestion_ids = used_ids.clone();
    suggestion_ids.extend(contents.iter().flat_map(|contents| {
        partner_ids_on_disk(bob_dir, Path::new(&relative_target), contents)
    }));
    let mut suggestions = Vec::new();
    if let Some(owner_id) = detail.owner_id
        && !suggestion_ids.iter().any(|id| id == &owner_id)
    {
        suggestions.push(owner_id.clone());
        suggestion_ids.push(owner_id);
    }
    if !detail.body.is_empty() {
        for suggestion in
            suggest_ids(&detail.body, detail.marker, &suggestion_ids)
        {
            if suggestions.len() == 3 {
                break;
            }
            if !suggestions.contains(&suggestion) {
                suggestions.push(suggestion);
            }
        }
    }
    BlockIdField {
        route: detail.stem,
        relative_target,
        note_exists,
        marker: detail.marker.to_string(),
        marker_range: BlockIdMarkerRange {
            start: detail.marker_range.0,
            end: detail.marker_range.1,
        },
        intent: BlockIdIntent::New,
        destination_kind: None,
        body: detail.body,
        allowed_character: allowed_character.to_string(),
        allowed_description: allowed_description.to_string(),
        suggestions,
        used,
        goto: None,
        owner_line: Some(detail.owner_line),
        splice: Some(BlockIdSplice {
            range: BlockIdMarkerRange {
                start: detail.splice.range.0,
                end: detail.splice.range.1,
            },
            before: detail.splice.before,
            after: detail.splice.after,
        }),
    }
}

/// Whole marker token range from `@` through any suffix: the whitespace-free
/// token holding the replacement. Falls back to the replacement itself.
fn marker_token_range(
    raw_text: &str,
    replacement: (usize, usize),
) -> BlockIdMarkerRange {
    let bytes = raw_text.as_bytes();
    let mut start = replacement.0;
    while start > 0 {
        let prev = start - 1;
        if !raw_text.is_char_boundary(prev) {
            start = prev;
            continue;
        }
        let byte = bytes[prev];
        if byte.is_ascii_whitespace() {
            break;
        }
        start = prev;
    }
    let mut end = replacement.1;
    // Include a directly attached project-note seal.
    if raw_text
        .get(end..)
        .is_some_and(|rest| rest.starts_with('@'))
    {
        end += 1;
    }
    while end < raw_text.len() {
        if !raw_text.is_char_boundary(end) {
            end += 1;
            continue;
        }
        let byte = bytes[end];
        if byte.is_ascii_whitespace() {
            break;
        }
        // Include the `#name` and `=<X>`/`=x` tail so highlighting covers
        // the whole marker token.
        end += 1;
    }
    // A recipe is never part of the token, whatever whitespace separates it.
    let (start, end) =
        edit_range_before_tail(raw_text, (start, end), replacement.1)
            .unwrap_or(replacement);
    BlockIdMarkerRange { start, end }
}

/// `link` exactly when Bob's own whole-item parse would classify the item as
/// `pomodoro_link` -- or as a `task_dependency` update to an existing task
/// (the `&... @route:<id>` colon alias) -- once a valid ID fills the part.
/// Substitutes a placeholder ID into the replacement range and re-runs the
/// editor parser so intent can never drift from capture semantics.
fn detect_colon_intent(
    raw_text: &str,
    cursor: usize,
    request: &BlockIdRequest<'_>,
) -> BlockIdIntent {
    let original_index = match editor_item_at(raw_text, cursor) {
        Some(item) => item.index,
        None => return BlockIdIntent::New,
    };
    let (start, end) = request.replacement;
    if start > raw_text.len() || end > raw_text.len() || start > end {
        return BlockIdIntent::New;
    }
    let mut modified = String::with_capacity(raw_text.len() + 1);
    modified.push_str(&raw_text[..start]);
    modified.push('x');
    modified.push_str(&raw_text[end..]);
    let parsed = parse_for_editor(&modified);
    let matches = parsed
        .items
        .iter()
        .find(|item| item.index == original_index)
        .is_some_and(|item| {
            (item.mode == super::capture_language::EditorMode::PomodoroLink
                && item.diagnostics.is_empty())
                || (item.mode
                    == super::capture_language::EditorMode::TaskDependency
                    && item.dependency_target.as_ref().is_some_and(|target| {
                        target.kind
                            == super::capture_language::DependencyTargetKind::ExistingTask
                    })
                    && item.diagnostics.is_empty())
                || (item.mode
                    == super::capture_language::EditorMode::Incomplete
                    && item.needs
                        == vec![
                            super::capture_language::Need::PomodoroCloseTask,
                        ])
                // A link in an `x=` past item's all-link tail names an
                // existing task, even while a later `:` query is unpicked.
                || (matches!(
                    item.mode,
                    super::capture_language::EditorMode::PomodoroPast
                        | super::capture_language::EditorMode::Incomplete
                ) && item
                    .pomodoro_past
                    .as_ref()
                    .is_some_and(|past| !past.links.is_empty())
                    && item.diagnostics.is_empty())
        });
    if matches {
        BlockIdIntent::Link
    } else {
        BlockIdIntent::New
    }
}

/// Every live row's ID, deduplicated by first occurrence, in document order,
/// with 1-based lines. Frontmatter, fences, and comments hold no live rows.
pub(crate) fn collect_used(
    contents: &str,
    settings: &note_tasks::NoteTaskSettings,
) -> Vec<UsedBlockId> {
    let scan = note_tasks::scan(contents, settings);
    let mut seen: HashMap<String, UsedBlockId> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let lines: Vec<&str> = contents.split('\n').collect();
    for (line_index, id) in live_block_id_rows(contents) {
        if seen.contains_key(&id) {
            continue;
        }
        let line = lines[line_index];
        let line_text = line.strip_suffix('\r').unwrap_or(line);
        let line_no = line_index + 1;
        let entry = match scan.task_at(line_index) {
            Some(task) if task.block_id.as_deref() == Some(id.as_str()) => {
                UsedBlockId {
                    id: id.clone(),
                    line: line_no,
                    task: true,
                    status_symbol: Some(task.status_symbol),
                    status_name: Some(task.status_name.clone()),
                    text: task.description.clone(),
                }
            }
            _ => UsedBlockId {
                id: id.clone(),
                line: line_no,
                task: false,
                status_symbol: None,
                status_name: None,
                text: nontask_text(line_text, &id),
            },
        };
        order.push(id.clone());
        seen.insert(id, entry);
    }
    order
        .into_iter()
        .filter_map(|id| seen.remove(&id))
        .collect()
}

pub(crate) fn nontask_text(line: &str, id: &str) -> String {
    let trimmed = line.trim_end();
    let without_id = trimmed
        .strip_suffix(&format!("^{id}"))
        .unwrap_or(trimmed)
        .trim_end();
    let without_marker = strip_list_marker(without_id);
    const LIMIT: usize = 160;
    let trimmed = without_marker.trim();
    if trimmed.chars().count() <= LIMIT {
        return trimmed.to_string();
    }
    trimmed.chars().take(LIMIT).collect()
}

fn strip_list_marker(line: &str) -> &str {
    let trimmed = line.trim_start();
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest;
        }
        if trimmed == prefix.trim_end() {
            return "";
        }
    }
    let digit_len = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digit_len > 0 {
        let after_digits = &trimmed[digit_len..];
        let mut chars = after_digits.chars();
        if matches!(chars.next(), Some('.') | Some(')'))
            && chars.next().is_some_and(|next| next.is_whitespace())
        {
            return after_digits[1..].trim_start();
        }
    }
    trimmed
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "as", "at", "be", "by", "for", "from", "in", "into",
    "is", "it", "its", "my", "of", "on", "or", "our", "so", "that", "the",
    "their", "this", "to", "via", "with", "your",
];

/// Words authored IDs almost never keep. Content verbs such as `fix`,
/// `apply`, `research`, and `read` stay.
const FILLER_WORDS: &[&str] = &[
    "ability", "add", "all", "get", "make", "new", "should", "start",
    "support", "use",
];

/// Low-content lead-in phrases, longest first so a longer match wins.
const FILLER_LEADINS: &[&[&str]] = &[
    &["make", "it", "possible", "to"],
    &["figure", "out", "how", "to"],
    &["add", "support", "for"],
    &["add", "ability", "to"],
    &["make", "sure", "that"],
    &["figure", "out", "how"],
    &["make", "sure"],
    &["figure", "out"],
];

/// Leading verbs authored IDs drop when the remaining text still has 4+
/// content words. `fix`, `apply`, `research`, and `read` stay.
const SKIP_LEADING_VERBS: &[&str] = &[
    "allow",
    "ask",
    "build",
    "check",
    "clean",
    "create",
    "delete",
    "document",
    "enable",
    "ensure",
    "finish",
    "implement",
    "improve",
    "investigate",
    "let",
    "migrate",
    "move",
    "need",
    "plan",
    "please",
    "refactor",
    "remove",
    "rename",
    "review",
    "run",
    "stop",
    "try",
    "update",
    "want",
    "write",
];

/// Trailing words authored IDs almost never keep.
const WEAK_TRAILING: &[&str] = &[
    "bug",
    "code",
    "docs",
    "documentation",
    "file",
    "issue",
    "item",
    "items",
    "note",
    "notes",
    "stuff",
    "support",
    "task",
    "tasks",
    "test",
    "tests",
    "testing",
    "thing",
    "things",
    "today",
    "tonight",
    "work",
];

/// First suggestion uses 3 content words when that join fits in this many
/// bytes; otherwise the first 2. Vault calibration keeps mean first length
/// ≤ 17; a higher cap trades length for Jaccard.
const SUGGESTION_MAX_BYTES: usize = 32;
const FIRST_SUGGESTION_MAX_BYTES: usize = 20;

fn is_stopword(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

fn is_filler_word(word: &str) -> bool {
    FILLER_WORDS.contains(&word)
}

/// ASCII alphanumeric runs, lowercased. Non-ASCII characters are separators.
fn raw_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            current.push(byte.to_ascii_lowercase() as char);
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn words_in(text: &str) -> Vec<String> {
    raw_words(text)
        .into_iter()
        .filter(|word| !is_stopword(word))
        .collect()
}

/// Task-text content words: drop filler lead-ins, stopwords, and filler
/// words, keep content verbs that authored IDs keep.
fn content_words(text: &str) -> Vec<String> {
    let mut words = raw_words(text);
    for leadin in FILLER_LEADINS {
        if words.len() >= leadin.len()
            && words
                .iter()
                .zip(leadin.iter())
                .all(|(word, lead)| word == lead)
        {
            words.drain(..leadin.len());
            break;
        }
    }
    words.retain(|word| !is_stopword(word) && !is_filler_word(word));
    while words.len() >= 4
        && words
            .first()
            .is_some_and(|word| SKIP_LEADING_VERBS.contains(&word.as_str()))
    {
        words.remove(0);
    }
    while words.len() >= 2
        && words
            .last()
            .is_some_and(|word| WEAK_TRAILING.contains(&word.as_str()))
    {
        words.pop();
    }
    words
}

/// Closed `)` byte after an opening `(` at `open`, when present.
fn closing_paren_end(body: &str, open: usize) -> Option<usize> {
    let close = body.get(open + 1..)?.find(')')?;
    Some(open + 1 + close + 1)
}

/// `[label](destination)` starting at `index`. Wikilinks are not links.
fn markdown_link_at(body: &str, index: usize) -> Option<(&str, usize)> {
    if !body[index..].starts_with('[') || body[index..].starts_with("[[") {
        return None;
    }
    let close = body.get(index + 1..)?.find(']')?;
    let label = &body[index + 1..index + 1 + close];
    let after_label = index + 1 + close + 1;
    if !body
        .get(after_label..)
        .is_some_and(|rest| rest.starts_with('('))
    {
        return None;
    }
    let end = closing_paren_end(body, after_label)?;
    Some((label, end))
}

/// `scheme://…` or `www.` run starting at `index`.
fn url_run_end(body: &str, index: usize) -> Option<usize> {
    let rest = body.get(index..)?;
    let prefix = if rest.len() >= 4
        && rest.is_char_boundary(4)
        && rest[..4].eq_ignore_ascii_case("www.")
    {
        4
    } else {
        scheme_uri_prefix(rest)?
    };
    let mut end = index + prefix;
    while end < body.len() {
        if body.as_bytes()[end].is_ascii_whitespace() {
            break;
        }
        end += 1;
    }
    Some(end)
}

fn scheme_uri_prefix(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() {
        return None;
    }
    let mut i = 1;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'+' | b'.' | b'-'))
    {
        i += 1;
    }
    if rest.get(i..)?.starts_with("://") {
        Some(i + 3)
    } else {
        None
    }
}

/// Body with Markdown link destinations and bare URLs removed, labels kept.
fn prose_text(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        if !body.is_char_boundary(index) {
            index += 1;
            continue;
        }
        if let Some(end) = url_run_end(body, index) {
            out.push(' ');
            index = end;
            continue;
        }
        if let Some((label, end)) = markdown_link_at(body, index) {
            out.push_str(label);
            index = end;
            continue;
        }
        if body.as_bytes()[index] == b'('
            && index > 0
            && body.as_bytes()[index - 1] == b']'
            && let Some(end) = closing_paren_end(body, index)
        {
            index = end;
            continue;
        }
        let ch = body[index..].chars().next().expect("index in range");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn phrase_spans(body: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < body.len() {
        if !body.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let byte = bytes[index];
        if byte == b'`' {
            if let Some(close) = body[index + 1..].find('`') {
                phrases.push(body[index + 1..index + 1 + close].to_string());
                index = index + 1 + close + 1;
                continue;
            }
            index += 1;
        } else if byte == b'"' || body[index..].starts_with('“') {
            let open_len = if body[index..].starts_with('“') {
                3
            } else {
                1
            };
            let rest = &body[index + open_len..];
            let mut close_at = None;
            let mut offset = 0;
            while offset < rest.len() {
                if !rest.is_char_boundary(offset) {
                    offset += 1;
                    continue;
                }
                if rest[offset..].starts_with('"')
                    || rest[offset..].starts_with('”')
                {
                    close_at = Some(offset);
                    break;
                }
                offset += 1;
            }
            if let Some(close) = close_at {
                phrases.push(rest[..close].to_string());
                let close_len = if rest[close..].starts_with('”') {
                    3
                } else {
                    1
                };
                index = index + open_len + close + close_len;
                continue;
            }
            index += open_len;
        } else if byte == b'(' {
            // A `(` that directly follows `]` is a Markdown link destination.
            if index > 0 && bytes[index - 1] == b']' {
                if let Some(end) = closing_paren_end(body, index) {
                    index = end;
                    continue;
                }
                index += 1;
                continue;
            }
            if let Some(close) = body[index + 1..].find(')') {
                phrases.push(body[index + 1..index + 1 + close].to_string());
                index = index + 1 + close + 1;
                continue;
            }
            index += 1;
        } else if body[index..].starts_with("[[") {
            if let Some(close) = body[index + 2..].find("]]") {
                let inner = &body[index + 2..index + 2 + close];
                phrases.push(wikilink_phrase(inner));
                index = index + 2 + close + 2;
                continue;
            }
            index += 2;
        } else if let Some((label, end)) = markdown_link_at(body, index) {
            if !words_in(label).is_empty() {
                phrases.push(label.to_string());
            }
            index = end;
        } else {
            index += 1;
        }
    }
    phrases
}

pub(crate) fn wikilink_phrase(inner: &str) -> String {
    if let Some((_, alias)) = inner.split_once('|') {
        return alias.to_string();
    }
    let target = inner.split_once('#').map_or(inner, |(target, _)| target);
    target.rsplit('/').next().unwrap_or(target).to_string()
}

/// Replace each `[[target|alias]]` (or alias-less `[[path/Note]]`) with
/// the display text a reader sees: the alias, or the basename.
pub(crate) fn reduce_wikilinks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if text[index..].starts_with("[[")
            && let Some(close) = text[index + 2..].find("]]")
        {
            let inner = &text[index + 2..index + 2 + close];
            out.push_str(&wikilink_phrase(inner));
            index = index + 2 + close + 2;
            continue;
        }
        let ch = text[index..].chars().next().expect("index in range");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn join_truncated(words: &[String], marker: char) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let joined = words.join("-");
    let truncated = if joined.len() <= SUGGESTION_MAX_BYTES {
        joined
    } else {
        let prefix = &joined[..SUGGESTION_MAX_BYTES];
        match prefix.rfind('-') {
            Some(cut) if cut > 0 => joined[..cut].to_string(),
            _ => return None,
        }
    };
    if truncated.is_empty() || !is_valid_block_id(marker, &truncated) {
        return None;
    }
    Some(truncated)
}

/// Suggestions for `new` and `project_note` intents with a non-empty body:
/// at most 3, deterministic. Pure function.
pub(crate) fn suggest_ids(
    body: &str,
    marker: char,
    used_ids: &[String],
) -> Vec<String> {
    let used: HashSet<&str> = used_ids.iter().map(String::as_str).collect();
    suggest_ids_with_used(body, marker, &used)
}

/// Mint a block ID for a successor-link dependent (`docs/task-dependencies.md`
/// §12.4): the first [`suggest_ids_with_used`] candidate, else the first free
/// `task`, `task-2`, `task-3`, … ID. Pure function.
pub(crate) fn mint_block_id(description: &str, used: &HashSet<&str>) -> String {
    if let Some(first) = suggest_ids_with_used(description, '^', used)
        .into_iter()
        .next()
    {
        return first;
    }
    if !used.contains("task") {
        return "task".to_string();
    }
    for suffix in 2.. {
        let candidate = format!("task-{suffix}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
    }
    unreachable!("suffixes are unbounded")
}

/// [`suggest_ids`] with a caller-held used-ID set, so vault-wide scans can
/// build the set once per note instead of once per task. Pure function.
pub(crate) fn suggest_ids_with_used(
    body: &str,
    marker: char,
    used: &HashSet<&str>,
) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    // An agent link names who works the task, never what it is.
    let body = &crate::native::agents::links::strip_agent_links(body);

    let prose = content_words(&prose_text(&reduce_wikilinks(body)));
    let three = if prose.is_empty() {
        None
    } else {
        join_truncated(&prose[..prose.len().min(3)], marker)
    };
    let two = if prose.len() >= 2 {
        join_truncated(&prose[..2], marker)
    } else {
        None
    };
    let prefer_three = three
        .as_ref()
        .is_some_and(|id| id.len() <= FIRST_SUGGESTION_MAX_BYTES);
    if prefer_three {
        if let Some(id) = three.clone() {
            candidates.push(id);
        }
        if let Some(id) = two {
            candidates.push(id);
        }
    } else {
        if let Some(id) = two {
            candidates.push(id);
        }
        if let Some(id) = three {
            candidates.push(id);
        }
    }
    // Then the first phrase (code span, quoted phrase, link label, …)
    // when it is distinct.
    for phrase in phrase_spans(body) {
        let words = words_in(&phrase);
        if words.is_empty() {
            continue;
        }
        let take = words.len().min(4);
        if let Some(joined) = join_truncated(&words[..take], marker) {
            candidates.push(joined);
        }
        break;
    }

    // Deduplicate, preserving order.
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for candidate in candidates {
        if seen.insert(candidate.clone()) {
            deduped.push(candidate);
        }
    }
    // A candidate already in `used` takes the first free `-2`…`-9` suffix,
    // or is dropped when none is free. Membership is exact.
    let mut out = Vec::new();
    for candidate in deduped {
        if !used.contains(candidate.as_str()) {
            out.push(candidate);
        } else {
            let mut placed = None;
            for suffix in 2..=9 {
                let suffixed = format!("{candidate}-{suffix}");
                if suffixed.len() > 64 {
                    continue;
                }
                if !is_valid_block_id(marker, &suffixed) {
                    continue;
                }
                if !used.contains(suffixed.as_str())
                    && !seen.contains(&suffixed)
                {
                    placed = Some(suffixed);
                    break;
                }
            }
            if let Some(next) = placed {
                seen.insert(next.clone());
                out.push(next);
            }
        }
        if out.len() >= 3 {
            break;
        }
    }
    out.truncate(3);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> note_tasks::NoteTaskSettings {
        note_tasks::read_settings(Path::new("/tmp/bob-cli-no-vault"))
    }

    #[test]
    fn allowed_regex_agrees_with_validator_for_every_ascii_char() {
        let regex =
            regex::Regex::new(&format!("^{}$", BLOCK_ID_ALLOWED_CHARACTER))
                .expect("valid block-ID regex");
        for byte in 0..128u8 {
            let text = (byte as char).to_string();
            assert_eq!(
                regex.is_match(&text),
                collect_done::is_block_id_byte(byte),
                "block-ID rule drift for {byte:#04X}"
            );
        }
        for marker in [':', '^'] {
            assert_eq!(
                allowed_rule_for_marker(marker),
                (BLOCK_ID_ALLOWED_CHARACTER, BLOCK_ID_ALLOWED_DESCRIPTION),
                "marker {marker:?} must share one rule"
            );
        }
        assert!(!is_valid_block_id(':', "foo_bar"));
        assert!(is_valid_block_id(':', "foo-bar"));
        assert!(!is_valid_block_id('^', "foo_bar"));
    }

    #[test]
    fn suggestions_follow_the_pinned_examples() {
        let cases = [
            (
                "Fix flaky gkeep test",
                '^',
                vec!["fix-flaky-gkeep", "fix-flaky"],
            ),
            (
                "Add concept of \"agent data panels”!",
                '^',
                vec![
                    "concept-agent-data",
                    "concept-agent",
                    "agent-data-panels",
                ],
            ),
            (
                "Add support for new `%hold` directive!",
                '^',
                vec!["hold-directive", "hold"],
            ),
            (
                "Release v0.18.0!",
                '^',
                vec!["release-v0-18", "release-v0"],
            ),
            ("Tool", '^', vec!["tool-2"]),
            (
                "Try Opus with Blender. [💡](https://keep.google.com/u/0/#NOTE/x)",
                '^',
                vec!["try-opus-blender", "try-opus"],
            ),
            (
                "Try Opus with Blender. [💡](https://keep.google.com/u/0/#NOTE/x \"Open in Google Keep\")",
                '^',
                vec!["try-opus-blender", "try-opus"],
            ),
            (
                "See https://example.com/docs for details",
                '^',
                vec!["see-details"],
            ),
            (
                "See www.example.com for details",
                '^',
                vec!["see-details"],
            ),
            (
                "Fix (gkeep) flaky test",
                '^',
                vec!["fix-gkeep-flaky", "fix-gkeep", "gkeep"],
            ),
            (
                "Read [the handbook](https://example.com/guide) tonight",
                '^',
                vec!["read-handbook", "handbook"],
            ),
        ];
        for (body, marker, expected) in cases {
            let used = if body == "Tool" {
                vec!["tool".to_string()]
            } else {
                vec![]
            };
            assert_eq!(
                suggest_ids(body, marker, &used),
                expected.into_iter().map(str::to_string).collect::<Vec<_>>(),
                "body {body:?}"
            );
        }
        assert!(suggest_ids("é🚀", '^', &[]).is_empty());
    }

    #[test]
    fn suggestions_drop_filler_leadins_and_keep_content_verbs() {
        let hermes =
            suggest_ids("Add support for hermes LLM provider", '^', &[]);
        assert_eq!(
            hermes.first().map(String::as_str),
            Some("hermes-llm-provider")
        );
        assert!(hermes.iter().any(|id| id == "hermes-llm"), "{hermes:?}");
        assert_eq!(
            suggest_ids("Add ability to parse YAML files", '^', &[]),
            vec!["parse-yaml-files", "parse-yaml"]
        );
        assert_eq!(
            suggest_ids("Make sure that vault sync works", '^', &[]),
            vec!["vault-sync-works", "vault-sync"]
        );
        assert_eq!(
            suggest_ids("Make it possible to retry failed jobs", '^', &[]),
            vec!["retry-failed-jobs", "retry-failed"]
        );
        assert_eq!(
            suggest_ids("Figure out how to ship this", '^', &[]),
            vec!["ship"]
        );
        let flaky = suggest_ids("Fix flaky gkeep test", '^', &[]);
        assert!(
            flaky.first().is_some_and(|id| id.starts_with("fix-")),
            "{flaky:?}"
        );
    }

    #[test]
    fn suggestions_offer_code_span_phrase_and_honor_length_cap() {
        assert_eq!(
            suggest_ids("Enable the `%hold` directive today", '^', &[]),
            vec!["hold-directive", "hold"]
        );
        let long =
            suggest_ids("Fix authentication middleware timeout", '^', &[]);
        assert_eq!(
            long.first().map(String::as_str),
            Some("fix-authentication")
        );
        assert!(
            long.iter().any(|id| id == "fix-authentication-middleware"),
            "{long:?}"
        );
        assert!(
            "fix-authentication-middleware".len() > FIRST_SUGGESTION_MAX_BYTES
        );
    }

    #[test]
    fn first_suggestion_prefers_three_words_within_twenty_bytes() {
        // The 20-byte cap keeps mean first length ≤17 while preserving
        // Jaccard: a 19-byte three-word join stays first, a 21-byte join
        // falls back to two words. Both orders keep best-of-3 and top-3
        // unchanged since the other form remains second.
        let within =
            suggest_ids("Add support for hermes LLM provider", '^', &[]);
        assert_eq!(
            within.first().map(String::as_str),
            Some("hermes-llm-provider")
        );
        assert_eq!("hermes-llm-provider".len(), 19);
        assert!("hermes-llm-provider".len() <= FIRST_SUGGESTION_MAX_BYTES);

        let over = suggest_ids(
            "Review quarterly planning documentation update",
            '^',
            &[],
        );
        // `quarterly-planning-documentation` is 29 bytes, over the cap,
        // so the two-word form leads while the three-word form stays second.
        assert_eq!(
            over.first().map(String::as_str),
            Some("quarterly-planning")
        );
        assert!(over
            .iter()
            .any(|id| id == "quarterly-planning-documentation"));
        assert!(
            "quarterly-planning-documentation".len()
                > FIRST_SUGGESTION_MAX_BYTES
        );
    }

    /// Successor block-ID vectors (`docs/task-dependencies.md` §11.7). Each
    /// row feeds a raw task line through the successor mint pipeline — the
    /// body after the status box, cleaned with the default `#task` global
    /// filter exactly as `capture_complete` mints it — then through
    /// [`mint_block_id`] with the note's used IDs.
    #[test]
    fn successor_mints_follow_the_pinned_vectors() {
        fn mint(raw_line: &str, used_ids: &[&str]) -> String {
            let body = raw_line
                .find("] ")
                .map(|index| &raw_line[index + 2..])
                .unwrap_or(raw_line);
            let description =
                note_tasks::clean_description(body, "#task", None);
            let used: HashSet<&str> = used_ids.iter().copied().collect();
            mint_block_id(&description, &used)
        }

        // (SB id, raw task line, used IDs in the note, minted ID)
        let cases: &[(&str, &str, &[&str], &str)] = &[
            (
                "SB1",
                "- [?] #task Renew the library books",
                &[],
                "renew-library-books",
            ),
            (
                "SB2",
                "- [?] #task Fix apollo machine",
                &[],
                "fix-apollo-machine",
            ),
            (
                "SB3",
                "- [?] #task Add support for new `%hold` directive",
                &[],
                "hold-directive",
            ),
            (
                "SB4",
                "- [?] #task Review [[sase#^fix-apollo|apollo fix]] notes",
                &[],
                "apollo-fix",
            ),
            (
                "SB5",
                "- [?] #task Book flights [scheduled:: 2026-10-13] #task",
                &[],
                "book-flights",
            ),
            (
                "SB6",
                "- [?] #task Book flights [scheduled:: 2026-10-13] #task",
                &["book-flights"],
                "book-flights-2",
            ),
            (
                "SB7",
                "- [?] #task Fix it",
                &[
                    "fix", "fix-2", "fix-3", "fix-4", "fix-5", "fix-6",
                    "fix-7", "fix-8", "fix-9",
                ],
                "task",
            ),
            ("SB8", "- [?] #task é🚀", &[], "task"),
            ("SB9", "- [?] #task é🚀", &["task", "task-2"], "task-3"),
        ];
        for (id, raw_line, used_ids, expected) in cases {
            assert_eq!(
                mint(raw_line, used_ids),
                expected.to_string(),
                "{id} raw line {raw_line:?}"
            );
        }
    }

    #[test]
    fn used_covers_done_nontask_duplicates_and_document_order() {
        let contents = "# S\n- [ ] #task First ^bbb\n- [x] #task Done ^aaa\npara ^ccc\n- [ ] #task Again ^bbb\n";
        let used = collect_used(contents, &settings());
        let ids: Vec<&str> =
            used.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["bbb", "aaa", "ccc"]);
        assert_eq!(used[0].line, 2);
        assert!(used[0].task);
        assert_eq!(used[1].line, 3);
        assert!(used[1].task);
        assert_eq!(used[2].line, 4);
        assert!(!used[2].task);
        assert_eq!(used[2].text, "para");
    }

    /// Vault calibration for the shared block-ID suggester. Prints aggregate
    /// metrics only: no vault text, IDs, or paths enter the output.
    #[test]
    #[ignore = "set BOB_ID_CALIBRATION_VAULT to a vault of Markdown notes"]
    fn block_id_calibration() {
        let Some(root) = std::env::var_os("BOB_ID_CALIBRATION_VAULT") else {
            return;
        };
        let root = Path::new(&root);
        let pairs = collect_calibration_pairs(root);
        let mut top1 = 0usize;
        let mut top3 = 0usize;
        let mut jaccard_first = 0.0;
        let mut jaccard_best = 0.0;
        let mut first_len = 0.0;
        let mut authored_len = 0.0;
        let mut first_len_n = 0usize;
        let n = pairs.len();
        for (text, authored) in &pairs {
            let suggestions = suggest_ids(text, '^', &[]);
            authored_len += authored.len() as f64;
            if let Some(first) = suggestions.first() {
                first_len += first.len() as f64;
                first_len_n += 1;
                if first == authored {
                    top1 += 1;
                }
            }
            if suggestions.iter().any(|id| id == authored) {
                top3 += 1;
            }
            jaccard_first += suggestions
                .first()
                .map(|id| word_set_jaccard(id, authored))
                .unwrap_or(0.0);
            jaccard_best += suggestions
                .iter()
                .map(|id| word_set_jaccard(id, authored))
                .fold(0.0, f64::max);
        }
        let n_f = n as f64;
        println!("block_id_calibration n={n}");
        if n == 0 {
            return;
        }
        println!(
            "top1_exact={:.3} ({:.6})",
            top1 as f64 / n_f,
            top1 as f64 / n_f
        );
        println!(
            "top3_exact={:.3} ({:.6})",
            top3 as f64 / n_f,
            top3 as f64 / n_f
        );
        println!(
            "mean_jaccard_first={:.3} ({:.6})",
            jaccard_first / n_f,
            jaccard_first / n_f
        );
        println!(
            "mean_jaccard_best3={:.3} ({:.6})",
            jaccard_best / n_f,
            jaccard_best / n_f
        );
        println!(
            "mean_first_len={:.1}",
            if first_len_n == 0 {
                0.0
            } else {
                first_len / first_len_n as f64
            }
        );
        println!("mean_authored_len={:.1}", authored_len / n_f);
    }

    fn collect_calibration_pairs(root: &Path) -> Vec<(String, String)> {
        let settings = note_tasks::read_settings(root);
        let Ok(entries) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path.extension().is_some_and(|ext| ext == "md")
            })
            .collect();
        files.sort();
        let mut pairs = Vec::new();
        for path in files {
            let Ok(contents) = std::fs::read_to_string(&path) else {
                continue;
            };
            let scan = note_tasks::scan(&contents, &settings);
            for task in scan.tasks() {
                let Some(id) = task.block_id.as_deref() else {
                    continue;
                };
                if id == "prj" || id.is_empty() {
                    continue;
                }
                let line = contents
                    .lines()
                    .nth(task.line_index)
                    .unwrap_or(task.description.as_str());
                if task.task_kind == Some("ref")
                    || has_ref_token(line)
                    || line.contains("[[ref/")
                {
                    continue;
                }
                let text = strip_hash_tags(&task.description);
                if text.is_empty() {
                    continue;
                }
                pairs.push((text, id.to_string()));
            }
        }
        pairs
    }

    fn has_ref_token(line: &str) -> bool {
        line.split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("#ref"))
    }

    fn strip_hash_tags(text: &str) -> String {
        text.split_whitespace()
            .filter(|token| {
                let Some(rest) = token.strip_prefix('#') else {
                    return true;
                };
                rest.is_empty()
                    || !rest.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric()
                            || matches!(byte, b'_' | b'/' | b'-')
                    })
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn word_set_jaccard(left: &str, right: &str) -> f64 {
        let left_words = hyphen_words(left);
        let right_words = hyphen_words(right);
        if left_words.is_empty() && right_words.is_empty() {
            return 1.0;
        }
        let intersection = left_words.intersection(&right_words).count() as f64;
        let union = left_words.union(&right_words).count() as f64;
        if union == 0.0 {
            0.0
        } else {
            intersection / union
        }
    }

    fn hyphen_words(id: &str) -> HashSet<&str> {
        id.split('-').filter(|word| !word.is_empty()).collect()
    }
}
