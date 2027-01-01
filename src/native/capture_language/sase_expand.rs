//! Shared proof that `%sa` / `%sas` / `%sase` / trailing `%` can become an
//! empty `%sase:` recipe on an eligible task line.
//!
//! Completion and rewrite call [`prove_sase_directive_expansion`] with the
//! same editor policies and the real caret, so both paths accept the same
//! locations. The helper never calls rewrite or completion, and it never
//! scans the vault.
//!
//! With two or more configured machines the expansion stops at the colon,
//! where the MACHINE menu opens. Space keeps the default machine, and so does
//! a recipe sigil, which [`space_sase_recipe`] sets apart from the colon.
//! With capacity pacing on, the proof also carries a [`SaseAutoFill`].

use serde::Serialize;

use super::editor_model::{EditorMode, EditorParse, Need, Severity};
use super::editor_parse::parse_for_editor_with;
use super::model::EditorParseOptions;
use super::rewrite::{apply_text_edits, DraftRewrite, RewriteRule, TextEdit};
use super::sase_block::{
    cursor_in_sase_block, machine_slot_at, recipe_line_indent, SaseBlockSyntax,
};
use super::template;
use crate::native::agents::capacity::pick::pacing_machines;
use crate::native::config::AgentsConfig;
use crate::native::url_routing::is_url_list_line;

/// `bob capture --dry-run` facts an edit depends on, by their preview field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct StoredRecipeRequirement {
    /// Required `existing_sase_block.state` of the settled preview.
    pub(crate) existing_sase_block: &'static str,
}

impl StoredRecipeRequirement {
    /// The existing task must not own a recipe yet.
    pub(crate) const ABSENT: Self = Self {
        existing_sase_block: "absent",
    };
}

/// An optional second edit that writes `auto` in the empty machine slot, so
/// Bob picks the machine. Offsets are UTF-8 bytes into the draft with the
/// earlier edit applied. Clients that skip it open the MACHINE menu instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SaseAutoFill {
    /// The slot, where the caret already is.
    pub(crate) insert_at: usize,
    /// `auto` and its separator space, or the bare word when the draft
    /// already has that space.
    pub(crate) text: &'static str,
    /// Past the separator space either way.
    pub(crate) cursor_after: usize,
    /// Set when the item edits an existing task, whose stored recipe Bob does
    /// not read here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) requires: Option<StoredRecipeRequirement>,
}

/// Whole-token replacement that inserts an empty `%sase:` recipe on its own
/// indented line (or indents an existing recipe line in place).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaseDirectiveExpansion {
    /// Byte range of the typed token in the original draft.
    pub range: (usize, usize),
    /// Replacement covering `range`: on the first line, `eol + indent + "%sase: "`
    /// (or `"%sase:"` when a trailing separator space is reused or the machine
    /// menu opens); on a line beneath the task, any missing indentation plus
    /// `"%sase: "` (or `"%sase:"`).
    pub replacement: String,
    /// Caret after the separator space, ready for recipe text; right after
    /// the colon when the machine menu opens.
    pub cursor_after: usize,
    /// The caret is in the empty machine slot, so the MACHINE menu opens.
    pub opens_machine_menu: bool,
    /// Present only when that menu opens and a machine allows automatic work.
    pub fill: Option<SaseAutoFill>,
}

const SASE_SET_MARKER: &str = "%sase:";
const SASE_SHORTCUT: &str = "%sa";

/// Characters that start a recipe right after the colon, never a machine.
const RECIPE_SIGILS: [char; 4] = ['#', '%', '+', '{'];

/// Whether config offers a choice of machines after `%sase:`.
fn offers_machines(agents: Option<&AgentsConfig>) -> bool {
    agents.is_some_and(|config| config.machines.choices().is_some())
}

/// Lexical gate for [`space_sase_recipe`]: `%sase:` plus one glued recipe
/// sigil ends at `cursor`. Its caller then reads `agents.machines`.
pub(crate) fn sase_sigil_preflight(raw: &str, cursor: usize) -> bool {
    glued_sigil_at(raw, cursor).is_some()
}

/// The colon's end when `%sase:` and one recipe sigil end at `cursor`.
fn glued_sigil_at(raw: &str, cursor: usize) -> Option<usize> {
    let head = raw.get(..cursor)?.strip_suffix(RECIPE_SIGILS)?;
    head.ends_with(SASE_SET_MARKER).then_some(head.len())
}

/// Lexical gate for [`expand_sase_directive`]: an exact `%sa` ends at
/// `cursor` where the token may expand. Opaque recipe bytes, protected text,
/// and following prose stop here, before the caller loads any policy.
pub(crate) fn sase_shortcut_preflight(raw: &str, cursor: usize) -> bool {
    cursor
        .checked_sub(SASE_SHORTCUT.len())
        .filter(|start| raw.get(*start..cursor) == Some(SASE_SHORTCUT))
        .is_some_and(|start| expandable_site(raw, (start, cursor)).is_some())
}

/// The lexical half of the proof, which needs no policy. `Some(true)` reuses
/// the one separator space already after the token; `None` keeps the token
/// literal.
fn expandable_site(raw: &str, token_range: (usize, usize)) -> Option<bool> {
    let (token_start, token_end) = token_range;
    let before = raw.get(..token_start)?;
    if before.ends_with(|ch: char| {
        ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '@')
    }) {
        return None;
    }
    let escapes = before.len() - before.trim_end_matches('\\').len();
    if escapes % 2 == 1 {
        return None;
    }
    let reuse_space = trailing_separator_space(raw, token_end)?;
    let literal = cursor_in_sase_block(raw, token_end)
        || template::analyze(raw).directive.is_some()
        || super::record::in_record_field_value(raw, token_start, token_end)
        || token_site_is_protected(raw, token_start);
    (!literal).then_some(reuse_space)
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

/// What the text before a token on its line leaves unclosed.
pub(crate) struct OpenBefore {
    pub(crate) link: bool,
    pub(crate) code: bool,
    quote: bool,
}

pub(crate) fn open_before(raw: &str, token_start: usize) -> OpenBefore {
    let line_start =
        raw[..token_start].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let prefix = raw.get(line_start..token_start).unwrap_or("");
    let link = prefix
        .rfind("[[")
        .is_some_and(|open| !prefix[open + 2..].contains("]]"));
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
    OpenBefore {
        link,
        code: ticks % 2 == 1,
        quote: quotes % 2 == 1,
    }
}

/// Code spans, wikilinks, quotes, and fenced blocks keep `%sa` literal.
fn token_site_is_protected(raw: &str, token_start: usize) -> bool {
    let open = open_before(raw, token_start);
    if open.link || open.code || open.quote {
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

/// Whether `probed` splits into the same items as `original` once every offset
/// past the token moves by the net byte change. When `added_line` is true, the
/// edited item gains one line and every later item shifts down by one line.
fn same_item_boundaries(
    original: &EditorParse,
    probed: &EditorParse,
    token_range: (usize, usize),
    replacement_len: usize,
    added_line: bool,
) -> bool {
    let (token_start, token_end) = token_range;
    let line_delta = usize::from(added_line);
    let moved = |offset: usize| {
        if offset < token_end {
            offset
        } else {
            offset - (token_end - token_start) + replacement_len
        }
    };
    let mut seen_edited = false;
    original.items.len() == probed.items.len()
        && original
            .items
            .iter()
            .zip(&probed.items)
            .all(|(before, after)| {
                let owns_token =
                    before.start <= token_start && token_end <= before.end;
                let expected_lines = if owns_token {
                    seen_edited = true;
                    (before.line_start, before.line_end + line_delta)
                } else if seen_edited {
                    (
                        before.line_start + line_delta,
                        before.line_end + line_delta,
                    )
                } else {
                    (before.line_start, before.line_end)
                };
                before.index == after.index
                    && moved(before.start) == after.start
                    && expected_lines == (after.line_start, after.line_end)
                    && (owns_token || moved(before.end) == after.end)
            })
}

/// The indentation still missing from `current` to reach `desired`. Leaves
/// deeper or already-tabbed indentation alone.
fn missing_indent<'a>(current: &str, desired: &'a str) -> &'a str {
    if let Some(missing) = desired.strip_prefix(current) {
        missing
    } else {
        ""
    }
}

fn error_count(parse: &EditorParse) -> usize {
    parse
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count()
}

/// Prove that replacing `token_range` with an empty `%sase:` recipe line is a
/// valid editor-only expansion at `cursor`.
///
/// `cursor` is the request's real caret and must sit at the token's end. On
/// the task's own first physical line, the token may be `%`, `%sa`, `%sas`, or
/// `%sase` and moves onto an indented recipe line directly beneath it. Alone
/// on a line beneath the task, `%sa`, `%sas`, or `%sase` expands in place and
/// adds only the missing indentation. `options` must carry the draft's route
/// policies: the recipe text has to be the only thing the item still needs,
/// and the edit may not add an error or move an item boundary anywhere in the
/// draft.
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
    let reuse_space = expandable_site(raw, token_range)?;

    let original = parse_for_editor_with(raw, options);
    let item = original
        .items
        .iter()
        .find(|item| token_start >= item.start && token_end <= item.end)?;
    let physical_lines = super::split_physical_lines(raw);
    let first_line = physical_lines
        .iter()
        .find(|line| item.start >= line.start && item.start <= line.end)?;
    let token_line = physical_lines
        .iter()
        .find(|line| token_start >= line.start && token_end <= line.end)?;
    let desired_indent = recipe_line_indent(first_line.text);
    let (replacement_prefix, added_line) =
        if token_line.start == first_line.start {
            if item.mode == EditorMode::Ref
                || remainder_is_url_list_line(
                    raw,
                    first_line,
                    token_start,
                    token_end,
                )
            {
                return None;
            }
            let eol = super::preferred_eol(raw);
            (format!("{eol}{desired_indent}"), true)
        } else if token_line.start > first_line.start {
            if token == "%" {
                return None;
            }
            let line_prefix = raw.get(token_line.start..token_start)?;
            if !line_prefix.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
                return None;
            }
            if item.mode == EditorMode::Ref
                || is_url_list_line(first_line.text.trim())
            {
                return None;
            }
            (
                missing_indent(line_prefix, &desired_indent).to_string(),
                false,
            )
        } else {
            return None;
        };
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

    let opens_machine_menu = offers_machines(options.agents);
    let marker_suffix = if reuse_space || opens_machine_menu {
        ""
    } else {
        " "
    };
    let replacement =
        format!("{replacement_prefix}{SASE_SET_MARKER}{marker_suffix}");
    let mut candidate = raw.to_string();
    candidate.replace_range(token_start..token_end, &replacement);
    let marker_start = token_start + replacement_prefix.len();
    let marker_end = marker_start + SASE_SET_MARKER.len();
    let cursor_after = if reuse_space && !opens_machine_menu {
        marker_end + 1
    } else {
        token_start + replacement.len()
    };

    let probed = parse_for_editor_with(&candidate, options);
    if !same_item_boundaries(
        &original,
        &probed,
        token_range,
        replacement.len(),
        added_line,
    ) || error_count(&probed) > error_count(&original)
    {
        return None;
    }
    let probed_item = probed
        .items
        .iter()
        .find(|probed_item| probed_item.index == item.index)?;
    // Any other need means the item is not a finished target yet: `@work+`
    // still wants its task and a bare `@` its route.
    if probed_item.needs != [Need::SasePayload]
        || probed_item
            .diagnostics
            .iter()
            .any(|diag| diag.severity == Severity::Error)
    {
        return None;
    }
    let set = probed_item.sase_block.set()?;
    let has_separator = candidate
        .get(marker_end..)
        .is_some_and(|rest| rest.starts_with(' '));
    let payload_at = marker_end + usize::from(has_separator);
    if set.syntax != SaseBlockSyntax::InlineTail
        || !set.closed
        || set.marker_range != (marker_start, marker_end)
        || !matches!(
            set.payload_lines.as_slice(),
            [line] if (line.start, line.end) == (payload_at, payload_at)
        )
    {
        return None;
    }

    let fill = options
        .agents
        .filter(|agents| opens_machine_menu && pacing_machines(agents).is_ok())
        .map(|_| SaseAutoFill {
            insert_at: marker_end,
            text: if has_separator { "auto" } else { "auto " },
            cursor_after: marker_end + "auto ".len(),
            requires: probed_item
                .edits_existing_recipe()
                .then_some(StoredRecipeRequirement::ABSENT),
        });

    Some(SaseDirectiveExpansion {
        range: token_range,
        replacement,
        cursor_after,
        opens_machine_menu,
        fill,
    })
}

/// Typing lowercase `a` immediately after `%s` replaces `%sa` (or a whole
/// child `- %sa` bullet with its indentation) with an empty `%sase:` recipe
/// line: `\n  %sase: ` from the first line, or the missing indentation plus
/// `%sase: ` on a line beneath the task. With a choice of machines it stops at
/// the colon, in the MACHINE menu, and with capacity pacing on it also returns
/// the edit that writes `auto` there.
///
/// This is not a step of [`super::rewrite_draft_with`]: only the caller that
/// loaded the draft's full editor policies can offer it, so no later step can
/// repeat the proof with weaker defaults.
pub(crate) fn expand_sase_directive(
    raw: &str,
    cursor: usize,
    options: &EditorParseOptions<'_>,
) -> Option<(DraftRewrite, Option<SaseAutoFill>)> {
    if !sase_shortcut_preflight(raw, cursor) {
        return None;
    }
    let token_start = cursor - SASE_SHORTCUT.len();
    let SaseDirectiveExpansion {
        range: (edit_start, _),
        replacement,
        cursor_after,
        fill,
        ..
    } = prove_sase_directive_expansion(
        raw,
        cursor,
        (token_start, cursor),
        options,
    )
    .or_else(|| {
        expand_child_bullet_sase_directive(raw, cursor, token_start, options)
    })?;
    let edits = vec![TextEdit {
        start: edit_start,
        end: cursor,
        replacement,
    }];
    let text = apply_text_edits(raw, &edits);
    let rewrite = DraftRewrite {
        rule: Some(RewriteRule::ExpandSaseDirective),
        edits,
        text,
        cursor: Some(cursor_after),
        summary: Some("Expanded SASE recipe marker".to_string()),
        notices: Vec::new(),
        alias: None,
    };
    Some((rewrite, fill))
}

/// Rewrite-only expansion for `- %sa` as a whole child bullet: strip just the
/// bullet prefix, prove the shortcut on that copy, and map the single edit
/// back to cover the line's indentation, bullet prefix, and `%sa`. Both edits
/// give the same text, so every later offset holds. Never
/// strips a first-level task bullet in an `@route` list.
fn expand_child_bullet_sase_directive(
    raw: &str,
    cursor: usize,
    token_start: usize,
    options: &EditorParseOptions<'_>,
) -> Option<SaseDirectiveExpansion> {
    let draft = super::draft::split_capture_draft(raw);
    let child_line = draft.items.iter().find_map(|item| {
        item.lines.iter().skip(1).find(|line| {
            line.raw.start <= token_start && cursor <= line.raw.end
        })
    })?;
    let super::draft::AuthoredLineClass::Item(authored) =
        super::draft::classify_authored_line(child_line.raw)
    else {
        return None;
    };
    if authored.body_start != token_start {
        return None;
    }
    let indent_len = child_line.raw.text.len()
        - child_line.raw.text.trim_start_matches([' ', '\t']).len();
    let indent = &child_line.raw.text[..indent_len];
    let bullet_start = child_line.raw.start + indent_len;
    let mut stripped = raw.to_string();
    stripped.replace_range(bullet_start..token_start, "");
    let stripped_end = bullet_start + SASE_SHORTCUT.len();
    let expansion = prove_sase_directive_expansion(
        &stripped,
        stripped_end,
        (bullet_start, stripped_end),
        options,
    )?;
    Some(SaseDirectiveExpansion {
        range: (child_line.raw.start, cursor),
        replacement: format!("{indent}{}", expansion.replacement),
        ..expansion
    })
}

/// Typing a recipe sigil (`#`, `%`, `+`, or `{`) in the empty machine slot
/// keeps the default machine: `%sase:#` becomes `%sase: #`, the text the
/// marker has always produced. Only the separator is inserted, so the recipe
/// bytes stay exactly as typed. Without a choice of machines there is no
/// menu to leave, and the glued form keeps its literal meaning.
///
/// Like the MACHINE menu it leaves, this reads config alone: a route that
/// cannot hold a recipe is the preview's to refuse.
pub(crate) fn space_sase_recipe(
    raw: &str,
    cursor: usize,
    agents: Option<&AgentsConfig>,
) -> Option<DraftRewrite> {
    let colon = glued_sigil_at(raw, cursor)?;
    if !offers_machines(agents)
        || trailing_separator_space(raw, cursor).is_none()
        || template::analyze(raw).directive.is_some()
    {
        return None;
    }
    let edits = vec![TextEdit {
        start: colon,
        end: colon,
        replacement: " ".to_string(),
    }];
    let text = apply_text_edits(raw, &edits);
    // Prove the marker is a live machine slot, not protected or fenced text.
    let slot = machine_slot_at(&text, colon)?;
    let options = EditorParseOptions {
        agents,
        ..EditorParseOptions::routing_off()
    };
    parse_for_editor_with(&text, &options)
        .items
        .iter()
        .any(|item| {
            item.sase_block
                .set()
                .is_some_and(|set| set.marker_range.0 == slot.marker_start)
        })
        .then_some(DraftRewrite {
            rule: Some(RewriteRule::SpaceSaseRecipe),
            edits,
            text,
            cursor: Some(cursor + 1),
            summary: Some("Kept the default machine".to_string()),
            notices: Vec::new(),
            alias: None,
        })
}
