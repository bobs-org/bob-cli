//! Shared proof that `%sa` / `%sas` / `%sase` / trailing `%` can become an
//! empty `%sase:` recipe on an eligible task line.
//!
//! Completion and rewrite call [`prove_sase_directive_expansion`] so both
//! paths accept the same locations. The helper never calls rewrite or
//! completion, and it never scans the vault.

use super::editor_model::{EditorMode, Need, Severity};
use super::editor_parse::parse_for_editor_with;
use super::model::EditorParseOptions;
use super::rewrite::{
    apply_text_edits, DraftRewrite, RewritePolicies, RewriteRule, TextEdit,
};
use super::sase_block::SaseBlockSyntax;
use super::template;
use crate::native::url_routing::is_url_list_line;

/// Whole-token replacement that inserts an empty `%sase:` recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaseDirectiveExpansion {
    /// Byte range of the typed token in the original draft.
    pub range: (usize, usize),
    /// `%sase: ` or `%sase:` when a trailing separator space is reused.
    pub replacement: String,
    /// Caret after the separator space, ready for recipe text.
    pub cursor_after: usize,
}

const SASE_SET_MARKER: &str = "%sase:";
const SASE_SHORTCUT: &str = "%sa";

/// Cheap lexical gate: the three bytes ending at `cursor` are `%sa`.
pub(crate) fn sase_shortcut_preflight(raw: &str, cursor: usize) -> bool {
    cursor >= SASE_SHORTCUT.len()
        && cursor <= raw.len()
        && raw.is_char_boundary(cursor)
        && raw.is_char_boundary(cursor - SASE_SHORTCUT.len())
        && raw.get(cursor - SASE_SHORTCUT.len()..cursor) == Some(SASE_SHORTCUT)
}

/// Whether `at` is the physical end of its line, optionally after one
/// reusable separator space.
///
/// `Some(true)` reuses a single space immediately before LF, CRLF, CR, or
/// EOF. `Some(false)` is already at that terminator. `None` means following
/// text would become recipe bytes.
fn trailing_separator_space(raw: &str, at: usize) -> Option<bool> {
    if at > raw.len() || !raw.is_char_boundary(at) {
        return None;
    }
    let rest = &raw[at..];
    if is_physical_eol(rest) {
        return Some(false);
    }
    if let Some(after_space) = rest.strip_prefix(' ')
        && is_physical_eol(after_space)
    {
        return Some(true);
    }
    None
}

fn is_physical_eol(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with('\n') || rest.starts_with('\r')
}

/// A URL-only line stays a reference capture; stripping the typed token
/// must not leave a URL-list line even when routing is off in tests.
fn remainder_is_url_list_line(
    raw: &str,
    line: &super::RawLine<'_>,
    token_start: usize,
    token_end: usize,
) -> bool {
    let Some(line_text) = raw.get(line.start..line.end) else {
        return false;
    };
    if token_start < line.start || token_end > line.end {
        return false;
    }
    let rel_start = token_start - line.start;
    let rel_end = token_end - line.start;
    let mut remainder = String::with_capacity(
        line_text.len().saturating_sub(rel_end - rel_start),
    );
    remainder.push_str(&line_text[..rel_start]);
    remainder.push_str(&line_text[rel_end..]);
    is_url_list_line(remainder.trim())
}

/// Code spans, wikilinks, quotes, and fenced blocks keep `%sa` literal.
fn token_site_is_protected(raw: &str, token_start: usize) -> bool {
    let line_start = raw[..token_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = raw.get(line_start..token_start).unwrap_or("");
    if let Some(open) = prefix.rfind("[[") {
        let after_open = &prefix[open + 2..];
        if !after_open.contains("]]") {
            return true;
        }
    }
    let mut ticks = 0usize;
    let mut quotes = 0usize;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '`' {
            ticks += 1;
        }
        if ch == '"' || ch == '\u{201c}' || ch == '\u{201d}' {
            quotes += 1;
        }
    }
    if ticks % 2 == 1 || quotes % 2 == 1 {
        return true;
    }
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in raw.split('\n') {
        let line_end = offset + line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            offset = line_end + 1;
            continue;
        }
        if token_start >= offset && token_start <= line_end && in_fence {
            return true;
        }
        offset = line_end + 1;
    }
    false
}

fn editor_options_from_policies<'a>(
    policies: RewritePolicies<'a>,
) -> EditorParseOptions<'a> {
    EditorParseOptions {
        url_routing: None,
        has_global_destination: false,
        record_policy: policies.record,
        notebook_policy: policies.notebook,
        known_drawer_keys: None,
        global_route: None,
        priority_level_count: None,
        route_scopes: None,
        task_tags: policies.task_tags,
        machines: None,
        sase_blocks: true,
    }
}

/// Prove that replacing `token_range` with an empty `%sase:` recipe is a
/// valid editor-only expansion at `cursor`.
///
/// `cursor` must sit at the token's end. The token must be exact lowercase
/// `%`, `%sa`, `%sas`, or `%sase` on the task's own first physical line.
pub(crate) fn prove_sase_directive_expansion(
    raw: &str,
    cursor: usize,
    token_range: (usize, usize),
    options: &EditorParseOptions<'_>,
) -> Option<SaseDirectiveExpansion> {
    if !options.sase_blocks {
        return None;
    }
    let (token_start, token_end) = token_range;
    if token_start >= token_end
        || token_end > raw.len()
        || cursor != token_end
        || !raw.is_char_boundary(token_start)
        || !raw.is_char_boundary(token_end)
    {
        return None;
    }
    let token = raw.get(token_start..token_end)?;
    if !matches!(token, "%" | "%sa" | "%sas" | "%sase") {
        return None;
    }
    if token_start > 0 {
        let prev = raw.as_bytes()[token_start - 1];
        if prev.is_ascii_alphanumeric()
            || prev == b'_'
            || prev == b'-'
            || prev == b'@'
        {
            return None;
        }
        if prev == b'\\' {
            let mut run = 0usize;
            let mut i = token_start;
            while i > 0 && raw.as_bytes()[i - 1] == b'\\' {
                run += 1;
                i -= 1;
            }
            if run % 2 == 1 {
                return None;
            }
        }
    }
    let reuse_space = trailing_separator_space(raw, token_end)?;
    if template::analyze(raw).directive.is_some() {
        return None;
    }
    if super::record::in_record_field_value(raw, token_start, token_end) {
        return None;
    }
    if token_site_is_protected(raw, token_start) {
        return None;
    }

    let original = parse_for_editor_with(raw, options);
    let item = original
        .items
        .iter()
        .find(|item| token_start >= item.start && token_end <= item.end)?;
    let first_line = super::split_physical_lines(raw)
        .into_iter()
        .find(|line| item.start >= line.start && item.start <= line.end)?;
    if token_start < first_line.start || token_end > first_line.end {
        return None;
    }
    if item.mode == EditorMode::Ref
        || remainder_is_url_list_line(raw, &first_line, token_start, token_end)
    {
        return None;
    }
    if item
        .diagnostics
        .iter()
        .any(|diag| diag.severity == Severity::Error)
    {
        return None;
    }
    if !item.sase_block.is_no_edit() {
        return None;
    }
    if token != "%" && !item.needs.contains(&Need::SaseBlock) {
        return None;
    }

    let replacement = if reuse_space {
        SASE_SET_MARKER.to_string()
    } else {
        format!("{SASE_SET_MARKER} ")
    };
    let mut candidate = raw.to_string();
    candidate.replace_range(token_start..token_end, &replacement);
    let cursor_after = if reuse_space {
        token_start + SASE_SET_MARKER.len() + 1
    } else {
        token_start + replacement.len()
    };
    let marker_range = (token_start, token_start + SASE_SET_MARKER.len());

    let probed = parse_for_editor_with(&candidate, options);
    let probed_item = probed
        .items
        .iter()
        .find(|probed_item| probed_item.index == item.index)?;
    if probed_item
        .diagnostics
        .iter()
        .any(|diag| diag.severity == Severity::Error)
    {
        return None;
    }
    let set = probed_item.sase_block.set()?;
    if set.syntax != SaseBlockSyntax::InlineTail
        || !set.closed
        || !set.payload.trim().is_empty()
        || set.marker_range != marker_range
    {
        return None;
    }
    if !probed_item.needs.contains(&Need::SasePayload) {
        return None;
    }

    Some(SaseDirectiveExpansion {
        range: token_range,
        replacement,
        cursor_after,
    })
}

/// Typing lowercase `a` immediately after `%s` inserts `se: ` (or `se:`
/// when a trailing separator space is reused) so `%sa` becomes `%sase: `
/// with the caret after the space.
pub(crate) fn expand_sase_directive(
    raw: &str,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    if !sase_shortcut_preflight(raw, cursor) {
        return None;
    }
    let token_start = cursor - SASE_SHORTCUT.len();
    let options = editor_options_from_policies(policies);
    let expansion = prove_sase_directive_expansion(
        raw,
        cursor,
        (token_start, cursor),
        &options,
    )?;
    let reuse_space = trailing_separator_space(raw, cursor)?;
    let insert = if reuse_space { "se:" } else { "se: " };
    let edits = vec![TextEdit {
        start: cursor,
        end: cursor,
        replacement: insert.to_string(),
    }];
    let text = apply_text_edits(raw, &edits);
    debug_assert_eq!(text, {
        let mut expected = raw.to_string();
        expected.replace_range(token_start..cursor, &expansion.replacement);
        expected
    });
    Some(DraftRewrite {
        rule: Some(RewriteRule::ExpandSaseDirective),
        edits,
        text,
        cursor: Some(expansion.cursor_after),
        summary: Some("Expanded SASE recipe marker".to_string()),
        notices: Vec::new(),
        alias: None,
    })
}
