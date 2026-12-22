//! Draft absorption and text edits.

use super::alias_tip::{AliasId, AliasStamp};
use super::close_selection::{
    classify_whole_item_close, close_marker_may_follow,
    is_sized_whole_item_close_shape, lex_close_prefix, lex_close_selection,
    retired_whole_item_close_rewrite, ClosePrefixCase, ClosePrefixOutcome,
};
use super::draft::*;
use super::editor_model::*;
use super::editor_parse::*;
use super::item::{
    is_adjust_or_shift_chain_token, is_session_chain_token, past_token_len,
};
use super::markers::is_route_token;
use super::model::*;
use super::notebook::NotebookRoutePolicy;
use super::project_tasks::{lex_project_task_id, TaskIdLex};
use super::record::RecordRoutePolicy;
use super::tokens::{is_block_id, link_eq_suffix};

/// Optional vault-backed policies for the `/` -> `#` alias and its typing
/// tip. The item-start `.` -> `@` and `\` -> `#` aliases need no policy
/// lookup. The caller performs any I/O; rewrite itself never touches the
/// filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RewritePolicies<'a> {
    pub(crate) notebook: Option<&'a NotebookRoutePolicy>,
    pub(crate) record: Option<&'a RecordRoutePolicy>,
    /// Task-tag catalog for the editor parses rewrite runs. `None` means
    /// the built-in default.
    pub(crate) task_tags: Option<&'a crate::native::task_tags::TaskTagCatalog>,
    /// `agents.machines`, for the `%sase:` marker's machine menu. `None`
    /// keeps the marker's single-machine behavior.
    pub(crate) machines: Option<&'a crate::native::config::MachinesPin>,
}

/// The result of applying the capture grammar's automatic draft rewrites to
/// `raw_text`. See [`rewrite_draft`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DraftRewrite {
    /// `None` when nothing changed.
    pub(crate) rule: Option<RewriteRule>,
    /// Sorted, non-overlapping edits into the original `raw_text`.
    pub(crate) edits: Vec<TextEdit>,
    /// `raw_text` with every edit applied; equals `raw_text` when `rule` is
    /// `None`.
    pub(crate) text: String,
    /// `Some` exactly when a cursor was supplied, mapped through the edits.
    pub(crate) cursor: Option<usize>,
    /// A short human sentence describing what changed; `None` when `rule` is
    /// `None`.
    pub(crate) summary: Option<String>,
    /// Rule A5 (and future) explanations for why no rewrite happened.
    pub(crate) notices: Vec<String>,
    /// Which forward alias fired: `Some` exactly for
    /// [`RewriteRule::ExpandSigilAlias`].
    pub(crate) alias: Option<AliasStamp>,
}

/// One `[start, end)` replacement into the original `raw_text`. Applying
/// every edit left-to-right yields [`DraftRewrite::text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextEdit {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) replacement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RewriteRule {
    AbsorbLocalMarker,
    AbsorbDeclaration,
    ExpandReqMarker,
    ExpandDrawerMarker,
    SwitchBlockIdSeparator,
    AttachRelationLabel,
    ToggleRelationDirection,
    ExpandSigilAlias,
    CollapseGlobalDestination,
    InsertTaskTagColon,
    ExpandSaseDirective,
    SpaceSaseRecipe,
}

impl RewriteRule {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::AbsorbLocalMarker => "absorb_local_marker",
            Self::AbsorbDeclaration => "absorb_declaration",
            Self::ExpandReqMarker => "expand_req_marker",
            Self::ExpandDrawerMarker => "expand_drawer_marker",
            Self::SwitchBlockIdSeparator => "switch_block_id_separator",
            Self::AttachRelationLabel => "attach_relation_label",
            Self::ToggleRelationDirection => "toggle_relation_direction",
            Self::ExpandSigilAlias => "expand_sigil_alias",
            Self::CollapseGlobalDestination => "collapse_global_destination",
            Self::InsertTaskTagColon => "insert_task_tag_colon",
            Self::ExpandSaseDirective => "expand_sase_directive",
            Self::SpaceSaseRecipe => "space_sase_recipe",
        }
    }
}

/// Apply the capture grammar's editor typing assists to `raw_text`.
///
/// With an explicit `cursor`, a complete plain `@route:id` / `@route^id` /
/// `@route+id` marker that just grew a supported separator (`^`, `:`, `+`,
/// `.`, or `,`) is rewritten to the resolved separator and the appended
/// trigger is dropped. A glued `.` after `@route+id` acts as `^`, and later
/// dots toggle `^` ↔ `:`; a glued `,` acts as `+`. Typing `+` after `@route^id`
/// switches to `@route+id`, like
/// every other separator. Task
/// bullet IDs also accept a glued `.` to switch between `:id` and `^id`.
/// That rule never searches the draft: no cursor means absorption-only,
/// matching the historical `@@` contract. Sigil aliases at the cursor also
/// include close-outcome `x` → `!` and `s` → `*`.
///
/// Apply Rule A1's absorption to the bare `@@` at (or before, when
/// no cursor is given, the last one in source order at) `cursor`: claim the
/// item's own absorbable local destination marker, or else the draft's one
/// other declaration token, rewriting the bare token to `@@<payload>` and
/// deleting the token(s) it absorbed. Never fails; an input with no eligible
/// bare `@@` -- or whose local marker cannot be expressed as a declaration
/// (Rule A5), or whose item already has more than one local marker
/// (Rule A6) -- returns `rule: None` with `text` unchanged.
pub(crate) fn rewrite_draft(
    raw_text: &str,
    cursor: Option<usize>,
) -> DraftRewrite {
    rewrite_draft_with(raw_text, cursor, RewritePolicies::default())
}

/// Apply the capture grammar's editor typing assists with optional
/// notebook and record route policies.
///
/// Policy-aware assists include the requirement marker expansion, the
/// drawer marker expansion, the `/` -> `#` alias at a first-level bullet
/// start (notebook section menu), and the same alias glued to `@route`
/// (literal `/` on an album record route). The caller performs any vault
/// I/O (see [`req_marker_may_need_notebook_policy`],
/// [`drawer_marker_may_need_notebook_policy`],
/// [`bullet_sigil_may_need_notebook_policy`],
/// [`slash_route_may_need_album_policy`], and
/// [`record_sigil_may_need_album_policy`]); this function itself never
/// touches the filesystem.
pub(crate) fn rewrite_draft_with(
    raw_text: &str,
    cursor: Option<usize>,
    policies: RewritePolicies<'_>,
) -> DraftRewrite {
    if let Some(position) = cursor
        && let Some(rewrite) =
            super::sase_expand::space_sase_recipe(raw_text, position, policies)
    {
        return rewrite;
    }
    if cursor.is_some_and(|position| {
        super::sase_block::cursor_in_sase_block(raw_text, position)
    }) {
        return unchanged_rewrite(raw_text, cursor, Vec::new());
    }
    if let Some(position) = cursor
        && let Some(rewrite) = super::sase_expand::expand_sase_directive(
            raw_text, position, policies,
        )
    {
        return rewrite;
    }
    if !super::sase_block::may_contain_sase(raw_text) {
        return rewrite_masked_draft_with(raw_text, cursor, policies);
    }

    // Run ordinary capture assists on an offset-preserving source in which
    // recipe markers, fences, and their payload bytes are inert. Then apply
    // the same edit ranges to the original bytes so opaque recipe contents
    // survive unchanged.
    let masked = super::sase_block::mask_sase_blocks_in_raw(raw_text);
    let mut rewrite = rewrite_masked_draft_with(&masked, cursor, policies);
    rewrite.text = if rewrite.edits.is_empty() {
        raw_text.to_string()
    } else {
        apply_text_edits(raw_text, &rewrite.edits)
    };
    rewrite
}

fn rewrite_masked_draft_with(
    raw_text: &str,
    cursor: Option<usize>,
    policies: RewritePolicies<'_>,
) -> DraftRewrite {
    if super::template::analyze(raw_text).directive.is_some() {
        return unchanged_rewrite(raw_text, cursor, Vec::new());
    }
    if let Some(position) = cursor
        && let Some(rewrite) = insert_task_tag_colon(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = expand_req_marker(raw_text, position, policies)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) =
            expand_drawer_marker(raw_text, position, policies)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = collapse_global_destination(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) =
            switch_task_bullet_id_separator(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = switch_block_id_separator(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = attach_relation_label(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = toggle_relation_direction(raw_text, position)
    {
        return rewrite;
    }
    if let Some(position) = cursor
        && let Some(rewrite) = expand_sigil_alias(raw_text, position, policies)
    {
        return rewrite;
    }

    absorb_bare_declaration(raw_text, cursor)
}

/// Typing lowercase `o` immediately after `%` inserts the task-tag colon:
/// `Review %o` becomes `Review %o:` with the caret after the colon. The
/// bare `%o` token must end at the cursor and Bob's own completion grammar
/// must prove it opens the TAGS menu there; a caret inside `%o:hide` also
/// carries an empty query, so the replacement (not the query) decides.
/// The inserted colon never arms tag expansion or a typing tip.
fn insert_task_tag_colon(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    if cursor < 2 || cursor > raw_text.len() {
        return None;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
        || !raw_text.is_char_boundary(cursor - 2)
    {
        return None;
    }
    if raw_text.get(cursor - 2..cursor)
        != Some(super::directive::BARE_TASK_TAG_TOKEN)
    {
        return None;
    }
    let token_start = cursor - 2;
    let bytes = raw_text.as_bytes();
    if token_start > 0 {
        let prev = bytes[token_start - 1];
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
            while i > 0 && bytes[i - 1] == b'\\' {
                run += 1;
                i -= 1;
            }
            if run % 2 == 1 {
                return None;
            }
        }
    }
    if super::record::in_record_field_value(raw_text, cursor - 1, cursor) {
        return None;
    }
    if super::record::in_record_field_value(raw_text, token_start, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(raw_text, cursor)?;
    if field.context != super::completion::CompletionContext::TaskTag {
        return None;
    }
    if field.replacement != (token_start, cursor) {
        return None;
    }
    if raw_text.get(field.replacement.0..field.replacement.1)
        != Some(super::directive::BARE_TASK_TAG_TOKEN)
    {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.insert(cursor, ':');
    let new_cursor = cursor + 1;
    if wikilink_claims(&candidate, new_cursor) {
        return None;
    }
    let line_start = raw_text[..token_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = raw_text.get(line_start..token_start).unwrap_or("");
    if let Some(open) = prefix.rfind("[[") {
        let after_open = &prefix[open + 2..];
        if !after_open.contains("]]") {
            return None;
        }
    }
    {
        let mut ticks = 0usize;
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
        }
        if ticks % 2 == 1 {
            return None;
        }
    }
    {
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
            if ch == '"' || ch == '\u{201c}' || ch == '\u{201d}' {
                quotes += 1;
            }
        }
        if quotes % 2 == 1 {
            return None;
        }
    }
    {
        let lines: Vec<&str> = raw_text.split('\n').collect();
        let mut offset = 0usize;
        let mut in_fence = false;
        for line in &lines {
            let line_end = offset + line.len();
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
                offset = line_end + 1;
                continue;
            }
            if token_start >= offset && token_start <= line_end && in_fence {
                return None;
            }
            offset = line_end + 1;
        }
    }
    let swapped =
        super::completion::completion_field_at(&candidate, new_cursor)?;
    if swapped.context != super::completion::CompletionContext::TaskTag {
        return None;
    }
    if swapped.replacement.1 != new_cursor {
        return None;
    }
    if candidate.get(swapped.replacement.0..new_cursor)
        != Some(super::directive::TASK_TAG_PREFIX)
    {
        return None;
    }
    let edits = vec![TextEdit {
        start: cursor,
        end: cursor,
        replacement: ":".to_string(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    debug_assert_eq!(text, candidate);
    Some(DraftRewrite {
        rule: Some(RewriteRule::InsertTaskTagColon),
        edits,
        text,
        cursor: Some(new_cursor),
        summary: Some("Inserted task tag colon".to_string()),
        notices: Vec::new(),
        alias: None,
    })
}

/// Cheap lexical preflight for the requirement checkbox rewrite. It only
/// opts into a notebook-policy lookup when the cursor follows the space in
/// an authored dash-bullet `- [ ` start. The shared editor parser remains
/// the authority on whether that position is an eligible requirement.
pub(crate) fn req_marker_may_need_notebook_policy(
    raw_text: &str,
    cursor: usize,
) -> bool {
    if cursor > raw_text.len() || !raw_text.is_char_boundary(cursor) {
        return false;
    }
    let line_start =
        raw_text[..cursor].rfind('\n').map_or(0, |index| index + 1);
    let Some(prefix) = raw_text.get(line_start..cursor) else {
        return false;
    };
    let Some(indent) = prefix.strip_suffix("- [ ") else {
        return false;
    };
    indent.len() % 2 == 0 && indent.bytes().all(|byte| byte == b' ')
}

/// Expand the typed space in `- [` only when the same editor parser that
/// serves `capture-parse` resolves the hypothetical `[ ] ` as a requirement.
/// This keeps notebook, record, depth, and structural eligibility in the
/// shared resolver instead of reimplementing those rules in the editor
/// assist.
fn expand_req_marker(
    raw_text: &str,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    if !req_marker_may_need_notebook_policy(raw_text, cursor) {
        return None;
    }
    let start = cursor.checked_sub(1)?;
    let edits = vec![TextEdit {
        start,
        end: cursor,
        replacement: " ] ".to_string(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    let marker_start = cursor.checked_sub(2)?;
    let marker_end = cursor.checked_add(2)?;
    let options = EditorParseOptions {
        record_policy: policies.record,
        notebook_policy: policies.notebook,
        task_tags: policies.task_tags,
        ..EditorParseOptions::routing_off()
    };
    let parsed = super::editor_parse::parse_for_editor_with(&text, &options);
    let admitted = parsed.spans.iter().any(|span| {
        span.kind == SpanKind::ReqMarker
            && span.start == marker_start
            && span.end == marker_end
    });
    if !admitted {
        return None;
    }
    Some(DraftRewrite {
        rule: Some(RewriteRule::ExpandReqMarker),
        edits,
        text,
        cursor: Some(marker_end),
        summary: Some("Expanded requirement marker".to_string()),
        notices: Vec::new(),
        alias: None,
    })
}

/// Cheap lexical preflight for the drawer-marker typing rewrite: true when
/// the byte before `cursor` is a `*` that completes a lone-star (or an
/// editor-autopaired `**`) bullet body. The caller builds its bounded
/// notebook/record policy reads only when this returns true; the shared
/// editor parser remains the authority on whether that position admits a
/// container. Mid-line stars (multiplication, emphasis, the `*task`
/// blocking sigil after body text), checkbox content, and non-empty bodies
/// all return false.
pub(crate) fn drawer_marker_may_need_notebook_policy(
    raw_text: &str,
    cursor: usize,
) -> bool {
    drawer_star_site(raw_text, cursor).is_some()
}

/// A lone-star (or autopaired-star) bullet body ending at `cursor`: the byte
/// offset of the typed `*` and whether the editor already supplied its
/// closing pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DrawerStarSite {
    star: usize,
    paired: bool,
}

/// Locate the typed drawer star: the byte before `cursor` is `*`, the text
/// before it is a bullet start (indent, one `-`/`*`/`+` marker, blanks),
/// and the rest of the line is either empty (lone star) or exactly the
/// autopaired closing `*` (cursor between the pair with nothing else on the
/// line). Anything else stays literal.
fn drawer_star_site(raw_text: &str, cursor: usize) -> Option<DrawerStarSite> {
    if cursor == 0 || cursor > raw_text.len() {
        return None;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
        || raw_text.as_bytes().get(cursor - 1) != Some(&b'*')
    {
        return None;
    }
    let line_start = raw_text[..cursor - 1]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let prefix = raw_text.get(line_start..cursor - 1)?;
    let after_indent = prefix.trim_start_matches([' ', '\t']);
    let marker = after_indent.strip_prefix(['-', '*', '+'])?;
    if !marker.chars().all(|cell| cell == ' ' || cell == '\t') {
        return None;
    }
    let paired = raw_text.as_bytes().get(cursor) == Some(&b'*');
    if paired && !raw_text.is_char_boundary(cursor + 1) {
        return None;
    }
    let rest = raw_text.get(cursor + usize::from(paired)..)?;
    // The star must be the whole body: after an autopaired pair nothing
    // else may sit on the line, and after a lone star only blanks may
    // follow. This keeps `**bold**` caret jumps, `- * task` prose, and
    // `- ** Title` starts literal.
    if !rest.split('\n').next().unwrap_or("").trim().is_empty() {
        return None;
    }
    Some(DrawerStarSite {
        star: cursor - 1,
        paired,
    })
}

/// Expand a lone bullet `*` into the incomplete `****` drawer-marker state,
/// with the caret parked between the pairs (`**|**`). An editor-autopaired
/// `**` with the caret between the stars expands the same way. The edit is
/// admitted only when the shared editor parser accepts a hypothetical bold
/// title plus a nested note in that position, so every eligible creation
/// family (new and note-less existing tasks, project-note sections,
/// notebook seeds, record groups) expands while route-only notebook lists,
/// nested notes, plain bullets, checkboxes, and structural ineligibility
/// stay literal. No cursor means no typing assist; paste, templates, and
/// ordinary `bob capture` submissions never rewrite.
fn expand_drawer_marker(
    raw_text: &str,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    let site = drawer_star_site(raw_text, cursor)?;
    let line_start = raw_text[..site.star]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = raw_text[site.star..]
        .find('\n')
        .map_or(raw_text.len(), |offset| site.star + offset);
    let prefix = raw_text.get(line_start..site.star)?.to_string();
    let indent: String = prefix
        .chars()
        .take_while(|cell| *cell == ' ' || *cell == '\t')
        .collect();
    // The probe title is creatable in every family (alphanumeric, no
    // reserved key), so admission reports the position, never the title.
    let probe = "Drawer Probe";
    let probe_line = format!("{prefix}**{probe}**");
    let probe_text = format!(
        "{}{}\n{}  - probe note{}",
        &raw_text[..line_start],
        probe_line,
        indent,
        &raw_text[line_end..],
    );
    let options = EditorParseOptions {
        record_policy: policies.record,
        notebook_policy: policies.notebook,
        task_tags: policies.task_tags,
        ..EditorParseOptions::routing_off()
    };
    let parsed =
        super::editor_parse::parse_for_editor_with(&probe_text, &options);
    let title_start = line_start + prefix.len() + 2;
    let title_end = title_start + probe.len();
    let admitted = parsed.spans.iter().any(|span| {
        span.kind == SpanKind::DrawerBullet
            && span.start == title_start
            && span.end == title_end
    });
    if !admitted {
        return None;
    }
    let (replacement, new_cursor) = if site.paired {
        ("**".to_string(), cursor + 2)
    } else {
        ("***".to_string(), cursor + 1)
    };
    let edits = vec![TextEdit {
        start: cursor,
        end: cursor,
        replacement,
    }];
    let text = apply_text_edits(raw_text, &edits);
    Some(DraftRewrite {
        rule: Some(RewriteRule::ExpandDrawerMarker),
        edits,
        text,
        cursor: Some(new_cursor),
        summary: Some("Expanded drawer marker".to_string()),
        notices: Vec::new(),
        alias: None,
    })
}

/// Cheap lexical preflight for the notebook-aware `/` (and `#` tip) alias:
/// true when the byte before `cursor` is `/` or `#` sitting at a
/// first-level bullet start (`- /`, `* /`, `+ /`, and the `#` forms) inside
/// a list or below an item header, where the section-bullet menu could open.
/// The `capture-rewrite` adapter builds its bounded notebook policy read
/// only when this returns true; every other rewrite stays filesystem-free.
/// A doubled `//` (which stays literal), a glued `-/`, and a first-line
/// `/` after body text (`Buy milk /`) all return false.
pub(crate) fn bullet_sigil_may_need_notebook_policy(
    raw_text: &str,
    cursor: usize,
) -> bool {
    if cursor == 0 || cursor > raw_text.len() {
        return false;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
    {
        return false;
    }
    let sigil = match raw_text.as_bytes().get(cursor - 1) {
        Some(b'/') => b'/',
        Some(b'#') => b'#',
        _ => return false,
    };
    if sigil == b'/'
        && cursor
            .checked_sub(2)
            .and_then(|index| raw_text.as_bytes().get(index))
            == Some(&b'/')
    {
        return false;
    }
    let line_start = raw_text[..cursor - 1]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let Some(prefix) = raw_text.get(line_start..cursor - 1) else {
        return false;
    };
    let trimmed = prefix.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed.strip_prefix(['-', '*', '+']) else {
        return false;
    };
    if rest.is_empty() || !rest.chars().all(|cell| cell == ' ' || cell == '\t')
    {
        return false;
    }
    let draft = split_capture_draft(raw_text);
    let Some((item, line_index)) = draft.items.iter().find_map(|item| {
        item.lines
            .iter()
            .enumerate()
            .find(|(_, line)| {
                cursor >= line.raw.start && cursor <= line.raw.end
            })
            .map(|(line_index, _)| (item, line_index))
    }) else {
        return false;
    };
    if item.list.is_some() {
        return line_index == 0;
    }
    if line_index == 0 {
        return false;
    }
    let line = item.lines[line_index].raw;
    matches!(
        classify_authored_line_capped(line, TWO_LEVEL_CAP),
        AuthoredLineClass::Item(authored)
            if authored.depth.is_first()
    )
}

/// Cheap lexical preflight for the album-aware `/` (and `#` tip) alias:
/// returns the route when the byte before `cursor` is `/` or `#` glued to
/// a single-`@` `@<route>` token, where `<route>` satisfies
/// [`is_route_token`]. The `@` sits at a token boundary (start of text or
/// after whitespace) and is not `@@`. The `capture-rewrite` adapter builds
/// its one bounded album-head read only when this returns a route.
pub(crate) fn slash_route_may_need_album_policy(
    raw_text: &str,
    cursor: usize,
) -> Option<String> {
    if cursor == 0 || cursor > raw_text.len() {
        return None;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
    {
        return None;
    }
    match raw_text.as_bytes().get(cursor - 1) {
        Some(b'/') | Some(b'#') => {}
        _ => return None,
    }
    let prefix = raw_text.get(..cursor - 1)?;
    let at = prefix.rfind('@')?;
    if at > 0 && prefix.as_bytes().get(at - 1) == Some(&b'@') {
        return None;
    }
    if at > 0 {
        let before = prefix[..at].chars().next_back()?;
        if !before.is_whitespace() {
            return None;
        }
    }
    let route = prefix.get(at + 1..)?;
    if !is_route_token(route) {
        return None;
    }
    Some(route.to_string())
}

/// Cheap lexical preflight for the record-note comma alias and `+` tip:
/// true when the byte before `cursor` is `,` or `+`. The `capture-rewrite`
/// adapter builds its one bounded album-head read only when this is true
/// and [`super::record::candidate_dirs`] is non-empty. Every other rewrite
/// stays filesystem-free.
pub(crate) fn record_sigil_may_need_album_policy(
    raw_text: &str,
    cursor: usize,
) -> bool {
    if cursor == 0 || cursor > raw_text.len() {
        return false;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
    {
        return false;
    }
    matches!(raw_text.as_bytes().get(cursor - 1), Some(b',') | Some(b'+'))
}

/// Typing `.`, `;`, `,`, `-`, `\`, `/`, `=`, `x`, or `s` in a position where
/// its real sigil would open a picker or close-outcome slot swaps that byte
/// to `^`, `:`, `+`, `~`, `%`, `#`, `!`, or `*`. The candidate is checked by
/// the ordinary completion grammar or the close lexer, keeping the assist
/// lexical and aligned with picker eligibility. Route-scope contexts plus lone
/// move-bullet sigils are accepted; a `.` that completes a `- ^^` choice
/// marker is also accepted. A comma glued to a complete target-run member
/// instead inserts ` +` to open the next parent-task picker. Typing `\` where
/// a bare `%` would open the directive menu aliases `%`, while `/` alone
/// aliases `#`. Typing `=` right
/// after a bare `~` that opens the Links To picker turns it into `~~` (Linked
/// From), while `~~=` turns back into `~`. A spaced `=` aliases `~` only where
/// a bare relation sigil would open Links To, and a spaced `.` aliases `@`
/// only where a bare `@` would open route completion (never after a bare
/// task checkbox) and the item is not already routed. Once the item already
/// owns a route marker, a spaced `.` tries `&` first and falls back to `@`
/// only where `&` cannot open. A lowercase `x` or `s` that
/// ends a close selection aliases `!` or `*`. Everywhere else `=` stays
/// literal, including inside a wikilink.
///
/// Lexical `@@route` collapse assist: typing `#`, `/`, `^`, `.`, `+`,
/// or `,` glued to a complete `@@route` collapses it to `@route#`/`^`/`+`
/// without reading the vault. It is its own rewrite rule (no alias stamp or
/// tip) and runs ahead of the dot fallback and ordinary aliases.
fn collapse_global_destination(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    if cursor == 0 || cursor > raw_text.len() {
        return None;
    }
    if !raw_text.is_char_boundary(cursor)
        || !raw_text.is_char_boundary(cursor - 1)
    {
        return None;
    }
    let trigger = *raw_text.as_bytes().get(cursor - 1)?;
    let mapped = match trigger {
        b'#' | b'/' => '#',
        b'^' | b'.' => '^',
        b'+' | b',' => '+',
        _ => return None,
    };
    // Scan the glued route backwards: `[A-Za-z0-9_-]+` ending at `cursor-1`.
    let bytes = raw_text.as_bytes();
    let route_end = cursor - 1;
    let mut route_start = route_end;
    while route_start > 0 {
        let byte = bytes[route_start - 1];
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' {
            // ASCII bytes are always char boundaries.
            route_start -= 1;
        } else {
            break;
        }
    }
    if route_start == route_end {
        return None;
    }
    let route = raw_text.get(route_start..route_end)?;
    if !is_route_token(route) {
        return None;
    }
    if route_start < 2 {
        return None;
    }
    if raw_text.get(route_start - 2..route_start)? != "@@" {
        return None;
    }
    let token_start = route_start - 2;
    if !raw_text.is_char_boundary(token_start) {
        return None;
    }
    // Complete token boundary: the trigger sits at the caret and the next
    // byte (when present) ends the token. Already-suffixed globals such as
    // `@@cash#sec` (cursor after `#`) keep their trailing text, so the next
    // byte is non-whitespace there and the collapse refuses.
    if let Some(next) = bytes.get(cursor)
        && !matches!(next, b' ' | b'\t' | b'\n' | b'\r')
    {
        return None;
    }
    // Token start boundary: `@@` must not continue a larger word and must
    // not be escaped. A preceding route byte or `@` means no boundary;
    // an odd run of backslashes escapes the token.
    if token_start > 0 {
        let prev = bytes[token_start - 1];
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
            while i > 0 && bytes[i - 1] == b'\\' {
                run += 1;
                i -= 1;
            }
            if run % 2 == 1 {
                return None;
            }
        }
    }
    // Quoted prose / code: refuse when the token sits inside an unclosed
    // wikilink, inline code span, or double-quoted span on its line.
    let line_start = raw_text[..token_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = raw_text.get(line_start..token_start).unwrap_or("");
    // Wikilink: an unclosed `[[` before the token on this line.
    if let Some(open) = prefix.rfind("[[") {
        let after_open = &prefix[open + 2..];
        if !after_open.contains("]]") {
            return None;
        }
    }
    // Inline code: odd unescaped backticks before the token on this line.
    {
        let mut ticks = 0usize;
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
        }
        if ticks % 2 == 1 {
            return None;
        }
    }
    // Double-quoted prose: odd unescaped `"` before the token on this line
    // (exact-name and quoted text stay literal).
    {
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
            if ch == '"' || ch == '\u{201c}' || ch == '\u{201d}' {
                quotes += 1;
            }
        }
        if quotes % 2 == 1 {
            return None;
        }
    }
    // Fenced code: refuse when the token line sits inside a fenced block.
    {
        let lines: Vec<&str> = raw_text.split('\n').collect();
        let mut offset = 0usize;
        let mut in_fence = false;
        for line in &lines {
            let line_end = offset + line.len();
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                // A fence marker toggles only when it opens/closes cleanly;
                // inline spans never toggle here.
                in_fence = !in_fence;
                offset = line_end + 1;
                continue;
            }
            if token_start >= offset && token_start <= line_end && in_fence {
                return None;
            }
            offset = line_end + 1;
        }
    }
    let replacement = format!("@{route}{mapped}");
    let edits = vec![TextEdit {
        start: token_start,
        end: cursor,
        replacement: replacement.clone(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    debug_assert_eq!(
        &text[token_start..token_start + replacement.len()],
        &replacement
    );
    Some(DraftRewrite {
        rule: Some(RewriteRule::CollapseGlobalDestination),
        edits,
        text,
        cursor: Some(token_start + replacement.len()),
        summary: Some(format!(
            "Collapsed @@{route}{} to {replacement}",
            trigger as char
        )),
        notices: Vec::new(),
        alias: None,
    })
}

/// Two completion-gated fallbacks run after every rule above, so they never
/// change an existing alias. A spaced `.` that did not become `^` tries `&`
/// first once its item already owns a route marker, falling back to `@` only
/// where `&` cannot open; otherwise it tries `@` first and falls back to `&`.
/// Each fires only where the winning bare sigil would open route completion
/// or the Depends On picker. A spaced `;` that did not become `:` aliases
/// `*` wherever a bare `*` would open the Blocks picker. The `&` and `*`
/// fallbacks share the spaced `.` -> `@` position guard, so a `.` or `;`
/// at a later line of the same item or at an ordinary bullet-body start
/// stays literal. The `.` lane has one close-specific exception: a bare
/// first-level Work Log bullet head may become `*` when the shared parser
/// proves that star head. At an empty item start, `\` tries the `#` task-type
/// alias before the directive `%` alias; the
/// two cannot both match because the `%` lane already refuses a line-start
/// `\`. At an empty item start, `.` tries `@` route completion before either
/// route or dependency completion.
/// A comma glued to a complete `@route:id` / `@route^id` is claimed earlier
/// by `switch_block_id_separator`, before this alias lane runs. A glued `.`
/// inside an `x=` past token is claimed earlier by the past-segment alias,
/// before the `.` lanes below.
fn expand_sigil_alias(
    raw_text: &str,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    let start = cursor.checked_sub(1)?;
    let alias = raw_text.get(start..cursor)?;
    if alias == "-" {
        return expand_past_segment_alias(raw_text, start, cursor, "-");
    }
    if alias == "x" || alias == "s" {
        return expand_close_outcome_alias(raw_text, start, cursor);
    }
    if alias == "=" {
        return expand_relation_flip_alias(raw_text, start, cursor).or_else(
            || expand_relation_equals_alias(raw_text, start, cursor, policies),
        );
    }
    if alias == "\\" {
        return expand_item_start_hash_alias(raw_text, start, cursor, "\\")
            .or_else(|| expand_directive_alias(raw_text, start, cursor));
    }
    if alias == "/" {
        return expand_hash_alias(raw_text, start, cursor, policies);
    }
    if alias == "," {
        let token = tokenize_with_spans(raw_text)
            .into_iter()
            .find(|token| token.end == cursor)?;
        return expand_parent_task_comma_alias(
            raw_text, start, cursor, token, policies,
        );
    }
    if alias == "." {
        // Record field values are opaque: a spaced `.` inside a first-level
        // `key::` value never aliases, even where a bare sigil would open a
        // picker in ordinary task text.
        if super::record::in_record_field_value(raw_text, start, cursor) {
            return None;
        }
        if let Some(rewrite) =
            expand_past_segment_alias(raw_text, start, cursor, ".")
        {
            return Some(rewrite);
        }
        if let Some(rewrite) =
            expand_dot_work_log_star_alias(raw_text, start, cursor)
        {
            return Some(rewrite);
        }
        if let Some(rewrite) =
            expand_dot_block_id_alias(raw_text, start, cursor)
        {
            return Some(rewrite);
        }
        if let Some(rewrite) =
            expand_item_start_route_alias(raw_text, start, cursor, ".")
        {
            return Some(rewrite);
        }
        if alias_item_is_routed(raw_text, start, cursor) {
            return expand_dot_dependency_alias(raw_text, start, cursor)
                .or_else(|| expand_dot_route_alias(raw_text, start, cursor));
        }
        return expand_dot_route_alias(raw_text, start, cursor)
            .or_else(|| expand_dot_dependency_alias(raw_text, start, cursor));
    }
    if alias == ";" {
        // Same opacity as `.` above: a spaced `;` inside a record value
        // stays literal instead of becoming `:` or `*`.
        if super::record::in_record_field_value(raw_text, start, cursor) {
            return None;
        }
        return expand_semicolon_colon_alias(raw_text, start, cursor).or_else(
            || expand_semicolon_blocked_task_alias(raw_text, start, cursor),
        );
    }
    None
}

/// Typing `;` where `:` would open a Pomodoro Block ID, Task Link, or Move
/// picker aliases `:`, and so does a `;` typed right after a `%o` task-tag
/// directive where the swapped `%o:` opens the TAGS menu at the token end.
/// Everywhere else the `;` handling falls through to
/// [`expand_semicolon_blocked_task_alias`].
fn expand_semicolon_colon_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    let allowed_context = super::completion::CompletionContext::PomodoroBlockId;
    let token = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)?;
    if token.end != cursor {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, ":");
    if let Some(field) =
        super::completion::completion_field_at(&candidate, cursor)
    {
        let allowed = if field.context == allowed_context {
            field.replacement.0 == cursor
        } else if field.context == super::completion::CompletionContext::TaskTag
        {
            // Only the `;` that completes the `%o:` prefix: the swapped
            // token is exactly `%o:` and ends at the caret.
            field.replacement.1 == cursor
                && candidate.get(field.replacement.0..cursor)
                    == Some(super::directive::TASK_TAG_PREFIX)
        } else {
            // `task_link_item` is the whole-item picker alias. A `:` query
            // inside an `x=` link tail is not an item start, so `;` stays
            // literal there.
            (field.context == super::completion::CompletionContext::TaskLink
                && field.replacement == (start, cursor)
                && !on_past_item_parent_line(raw_text, start))
                || (field.context
                    == super::completion::CompletionContext::ProjectTaskMove
                    && field.replacement == (cursor, cursor))
        };
        if allowed {
            let stamp = AliasStamp::new(
                match field.context {
                    super::completion::CompletionContext::PomodoroBlockId => {
                        AliasId::LinkAfterRoute
                    }
                    super::completion::CompletionContext::TaskLink => {
                        AliasId::TaskLinkItem
                    }
                    super::completion::CompletionContext::TaskTag => {
                        AliasId::TaskTagColon
                    }
                    _ => AliasId::MoveBulletColon,
                },
                ";",
                ':',
            )
            .at(match field.context {
                super::completion::CompletionContext::PomodoroBlockId => {
                    "right after a route"
                }
                super::completion::CompletionContext::TaskLink => {
                    "at an item start"
                }
                super::completion::CompletionContext::TaskTag => {
                    "right after %o"
                }
                _ => "on a move bullet",
            });
            return Some(finish_sigil_alias(
                raw_text, &candidate, start, cursor, stamp,
            ));
        }
    }
    // Choice alias: `.` that completes a `- ^^` marker while the picker is
    // closed. `;` never aliases here: `- ::` is the `move_choice_colon`
    // teaching error.
    None
}

/// True when `position` sits on the parent line of an `x=` past item.
fn on_past_item_parent_line(raw_text: &str, position: usize) -> bool {
    split_capture_draft(raw_text).items.iter().any(|item| {
        item.lines.first().is_some_and(|line| {
            line.raw.start <= position
                && position <= line.raw.end
                && line.raw.text.trim_start().starts_with("x=")
        })
    })
}

/// Typing `.` where `^` would open a Block ID picker aliases it to `^`.
/// A `.` that completes a `- ^^` choice marker on a sealed project-note
/// bullet also aliases `^`. Everywhere else the `.` handling falls through
/// to [`expand_dot_route_alias`].
fn expand_dot_block_id_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    let token = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)?;
    if token.end != cursor {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "^");
    if let Some(field) =
        super::completion::completion_field_at(&candidate, cursor)
    {
        let allowed = (field.context
            == super::completion::CompletionContext::TaskBlockId
            && field.replacement.0 == cursor)
            || (field.context
                == super::completion::CompletionContext::ProjectTaskMove
                && field.replacement == (cursor, cursor));
        if allowed {
            let stamp = if field.context
                == super::completion::CompletionContext::TaskBlockId
            {
                AliasStamp::new(AliasId::BlockIdAfterRoute, ".", '^')
                    .at("right after a route")
            } else {
                AliasStamp::new(AliasId::MoveBulletCaret, ".", '^')
                    .at("on a move bullet")
            };
            return Some(finish_sigil_alias(
                raw_text, &candidate, start, cursor, stamp,
            ));
        }
    }
    // Choice alias: `.` that completes a `- ^^` marker while the picker is
    // closed. Lexical only: the candidate line must be a first-level
    // bullet in a sealed project-note item whose move scan is a Choice
    // ending at the cursor.
    let draft = split_capture_draft(&candidate);
    let (item, line_index, line) = draft.items.iter().find_map(|item| {
        item.lines
            .iter()
            .enumerate()
            .find(|(_, line)| {
                cursor >= line.raw.start && cursor <= line.raw.end
            })
            .map(|(line_index, line)| (item, line_index, line.raw))
    })?;
    if line_index == 0 {
        return None;
    }
    let parsed = parse_editor_item(item).item;
    if !super::completion::has_sealed_project_note_marker(&parsed) {
        return None;
    }
    let AuthoredLineClass::Item(authored) =
        classify_authored_line_capped(line, TWO_LEVEL_CAP)
    else {
        return None;
    };
    if !authored.depth.is_first() {
        return None;
    }
    match super::move_bullet::scan_move_bullet(
        authored.body,
        authored.body_start,
        &candidate,
    )? {
        super::move_bullet::MoveBulletHit::Choice { span }
            if span.end == cursor => {}
        _ => return None,
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::MoveChoice, ".", '^'),
    ))
}

/// Typing `.` after a space or tab that follows body text aliases `@` only
/// where a bare `@` would open route completion and the item is not already
/// routed (routed items try `&` first; see [`alias_item_is_routed`]). A later
/// line of the same item, bullet-body
/// starts, a bare checkbox, glued words, code spans, and wikilink fields
/// stay literal.
fn expand_dot_route_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    if !spaced_alias_position_ok(raw_text, start) {
        return None;
    }
    if tokenize_with_spans(raw_text)
        .into_iter()
        .all(|token| token.end != cursor)
    {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "@");
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context != super::completion::CompletionContext::Route
        || field.replacement != (cursor, cursor)
    {
        return None;
    }
    let stamp =
        AliasStamp::new(AliasId::RouteAfterText, ".", '@').at("after a word");
    Some(finish_sigil_alias(
        raw_text, &candidate, start, cursor, stamp,
    ))
}

/// Whether the `.` item is already routed, so a spaced `.` should try `&`
/// before `@`: it owns a complete local route marker, or it is a task-list
/// bullet, which its header routes and where every `@` is refused.
///
/// Make the pre-key draft by removing the typed `.` (`start..cursor`) and
/// parse that draft, not the post-key one: with the `.` still present, a
/// trailing `@route:bar` is no longer the line's last token and parses as
/// prose. Find the item holding `start` and read its
/// `local_destination_markers`, which already lists exactly the complete,
/// item-owned markers on any of its lines (no `@@route` declarations,
/// incomplete markers, or record/notebook views).
fn alias_item_is_routed(raw_text: &str, start: usize, cursor: usize) -> bool {
    if start >= cursor
        || cursor > raw_text.len()
        || !raw_text.is_char_boundary(start)
        || !raw_text.is_char_boundary(cursor)
        || raw_text.get(start..cursor) != Some(".")
    {
        return false;
    }
    let mut pre_key = raw_text.to_string();
    pre_key.replace_range(start..cursor, "");
    let draft = split_capture_draft(&pre_key);
    let Some(item) = draft.items.iter().find(|item| {
        item.lines
            .iter()
            .any(|line| start >= line.raw.start && start <= line.raw.end)
    }) else {
        return false;
    };
    let task_list = item
        .list
        .as_ref()
        .is_some_and(|list| list.kind == ListKind::Tasks);
    task_list
        || !parse_editor_item(item)
            .item
            .local_destination_markers
            .is_empty()
}

/// Typing `.` after a space or tab that follows body text aliases `&` only
/// where a bare `&` would open the Depends On picker: first when the item
/// already owns a route marker, otherwise only where neither `^` nor `@`
/// applies. Item and bullet starts stay literal, like the `.` -> `@` alias.
fn expand_dot_dependency_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    expand_modifier_fallback_alias(
        raw_text,
        start,
        cursor,
        AliasStamp::new(AliasId::Dependency, ".", '&').at("once routed"),
        super::completion::CompletionContext::TaskDependency,
    )
}

/// Typing `;` after a space or tab that follows body text, where `:` does not
/// apply, aliases `*` only where a bare `*` would open the Blocks picker. A
/// line-initial `*` is a Markdown bullet, so those positions stay literal.
fn expand_semicolon_blocked_task_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    expand_modifier_fallback_alias(
        raw_text,
        start,
        cursor,
        AliasStamp::new(AliasId::BlockedTask, ";", '*').at("after a word"),
        super::completion::CompletionContext::BlockedTask,
    )
}

/// Shared gate for the `&` and `*` fallbacks: the spaced position guard, a
/// whole-token key ending at the cursor, no wikilink claim, and Bob's own
/// completion grammar opening exactly the wanted picker on the sigil byte.
/// The grammar is followed as-is; the alias adds no exclusions of its own.
fn expand_modifier_fallback_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    stamp: AliasStamp,
    wanted: super::completion::CompletionContext,
) -> Option<DraftRewrite> {
    if !spaced_alias_position_ok(raw_text, start) {
        return None;
    }
    if tokenize_with_spans(raw_text)
        .into_iter()
        .all(|token| token.end != cursor)
    {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, &stamp.sigil.to_string());
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context != wanted || field.replacement != (start, cursor) {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text, &candidate, start, cursor, stamp,
    ))
}

/// Typing lowercase `x` or `s` where a close selection accepts an outcome
/// marker aliases `!` or `*`. Locate the slot on the pre-key draft, then
/// lex the swapped selection: valid, incomplete, and competing-wildcards
/// prefixes fire; every other error stays literal.
fn expand_close_outcome_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    let alias = raw_text.get(start..cursor)?;
    let (sigil, id) = match alias {
        "x" => ('!', AliasId::CloseComplete),
        "s" => ('*', AliasId::ClosePark),
        _ => return None,
    };
    if odd_backtick_parity_before(raw_text, start) {
        return None;
    }
    let mut pre_key = raw_text.to_string();
    pre_key.replace_range(start..cursor, "");
    // Child bullets are excluded via the split item's line index. Tokenize
    // the physical line so an inline Work Log (`x log xs`) sees `log` before
    // the trailing `x` and stays literal; `split_capture_draft` would isolate
    // that `x` as its own trail item.
    let draft = split_capture_draft(&pre_key);
    let line_index = draft.items.iter().find_map(|item| {
        item.lines
            .iter()
            .enumerate()
            .find(|(_, line)| start >= line.raw.start && start <= line.raw.end)
            .map(|(line_index, _)| line_index)
    })?;
    if line_index != 0 {
        return None;
    }
    let line = split_physical_lines(&pre_key)
        .into_iter()
        .find(|line| start >= line.start && start <= line.end)?;
    let tokens = line_session_view_tokens(&line);
    let token_index = tokens.iter().position(|token| token.end == start)?;
    let token = tokens[token_index];
    let selection = close_outcome_selection(&token, token_index, &tokens)?;
    let mut candidate_body = selection;
    candidate_body.push(sigil);
    let display = format!("x{candidate_body}");
    let lexed = lex_close_selection(&candidate_body, 1, &display);
    if !close_marker_may_follow(&lexed) {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, &sigil.to_string());
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(id, alias, sigil),
    ))
}

fn odd_backtick_parity_before(raw_text: &str, start: usize) -> bool {
    let line_start = raw_text[..start].rfind('\n').map_or(0, |index| index + 1);
    raw_text
        .get(line_start..start)
        .map(|prefix| {
            prefix.bytes().filter(|byte| *byte == b'`').count() % 2 != 0
        })
        .unwrap_or(false)
}

fn close_lead_ok(token_index: usize, tokens: &[Token<'_>]) -> bool {
    if token_index == 0 {
        return true;
    }
    if is_sized_whole_item_close_shape(tokens[token_index].text) {
        return tokens[..token_index]
            .iter()
            .all(|token| is_adjust_or_shift_chain_token(token.text));
    }
    tokens[..token_index]
        .iter()
        .all(|token| is_session_chain_token(token.text))
}

fn close_outcome_selection(
    token: &Token<'_>,
    token_index: usize,
    tokens: &[Token<'_>],
) -> Option<String> {
    if retired_whole_item_close_rewrite(token.text).is_some() {
        return None;
    }
    if let Some(selection) = classify_whole_item_close(token.text) {
        if !close_lead_ok(token_index, tokens) {
            return None;
        }
        return Some(selection.to_string());
    }
    if past_token_len(token.text) == Some(token.text.len()) {
        if !close_lead_ok(token_index, tokens) {
            return None;
        }
        let split = super::past::split_past_token(token.text)?;
        if !split.has_second_eq {
            return None;
        }
        return Some(split.close_text);
    }
    let suffix = link_eq_suffix(token.text)?;
    // Aliases stay lowercase-only even on links that execute `X`.
    match lex_close_prefix(suffix, ClosePrefixCase::WholeItem, 0) {
        ClosePrefixOutcome::Valid(prefix) if prefix.x_len == 1 => {
            Some(prefix.after_x.to_string())
        }
        _ => None,
    }
}

/// Typing `-` or `.` inside an `x=` past token aliases `~` only where the
/// swapped text opens the `pomodoro_past_segment` completion field at the
/// cursor. For a new `~`, the field starts at the swapped byte; for `x=~-` →
/// `x=~~` (and `x=2~-` → `x=2~~`), the field starts at the prior `~`. A `-`
/// or `.` that extends a plain `#name` never aliases, because `-` and `.`
/// are name content there.
fn expand_past_segment_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    key: &str,
) -> Option<DraftRewrite> {
    // The `-` or `.` must belong to an `x=` past token in the original draft,
    // even when the token carries a quoted literal with spaces; prose,
    // bullet markers, and `=2-` start offsets stay literal.
    let token_start = {
        let draft = split_capture_draft(raw_text);
        let mut found = None;
        for item in &draft.items {
            for line in &item.lines {
                if line.raw.start <= start && start < line.raw.end {
                    let text = line.raw.text.trim_start();
                    let Some(token_len) = super::item::past_token_len(text)
                    else {
                        continue;
                    };
                    let line_token_start =
                        line.raw.start + line.raw.text.len() - text.len();
                    if start >= line_token_start
                        && start < line_token_start + token_len
                        && text.starts_with("x=")
                    {
                        found = Some(line_token_start);
                        break;
                    }
                }
            }
            if found.is_some() {
                break;
            }
        }
        found?
    };
    // A `-` or `.` that extends a plain `#name` is name content: the
    // pre-key token already contains a `#` that does not open a quoted
    // literal, and no `~` precedes the key.
    let pre_dash = raw_text.get(token_start..start)?;
    if let Some(hash_pos) = pre_dash.find('#') {
        let after_hash = &pre_dash[hash_pos + 1..];
        let quoted = after_hash.starts_with('"') || after_hash.starts_with('“');
        if !quoted && !pre_dash.contains('~') {
            return None;
        }
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "~");
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context
        != super::completion::CompletionContext::PomodoroPastSegment
    {
        return None;
    }
    // For `x=~-` → `x=~~`, the field starts at the prior `~`; otherwise it
    // starts at the swapped byte.
    let expected_start = if start > 0 && raw_text.as_bytes()[start - 1] == b'~'
    {
        start - 1
    } else {
        start
    };
    if field.replacement.0 != expected_start || field.replacement.1 != cursor {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::PastSegment, key, '~'),
    ))
}

/// Typing `.` as the first body token of a first-level Work Log bullet
/// aliases it to `*` only when the shared editor parser recognizes the
/// candidate as a close-log head or entry. This stays editor-only: ordinary
/// capture parsing continues to see the literal dot.
fn expand_dot_work_log_star_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    if raw_text.get(start..cursor)? != "."
        || !matches!(
            raw_text.as_bytes().get(cursor),
            None | Some(b'\n' | b' ' | b'\t')
        )
    {
        return None;
    }

    let line_start = raw_text[..start].rfind('\n').map_or(0, |index| index + 1);
    let prefix = raw_text.get(line_start..start)?;
    let bullet_prefix = prefix.trim_start_matches([' ', '\t']);
    let bytes = bullet_prefix.as_bytes();
    let is_bullet_prefix = bytes.len() >= 2
        && matches!(bytes[0], b'-' | b'*' | b'+')
        && matches!(bytes[1], b' ' | b'\t')
        && bytes[1..].iter().all(|byte| matches!(*byte, b' ' | b'\t'));

    let draft = split_capture_draft(raw_text);
    let line_index = draft.items.iter().find_map(|item| {
        item.lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.raw.start <= start && start < line.raw.end)
            .map(|(line_index, _)| line_index)
    })?;

    // Parent-line branch: `x .` → `x *` right after the close on its own
    // line. Requires a space or tab before the dot so a glued `x=.` past
    // segment or word never reaches this lane.
    if line_index == 0 {
        if is_bullet_prefix {
            return None;
        }
        if !matches!(
            raw_text.as_bytes().get(start.wrapping_sub(1)),
            Some(b' ' | b'\t')
        ) {
            return None;
        }
        let mut candidate = raw_text.to_string();
        candidate.replace_range(start..cursor, "*");
        let parsed = super::editor_parse::parse_for_editor_with(
            &candidate,
            &EditorParseOptions::routing_off(),
        );
        let fires = parsed.spans.iter().any(|span| {
            span.start == start
                && span.end == cursor
                && matches!(span.kind, SpanKind::PomodoroCloseLogIndex)
        }) || parsed.items.iter().any(|item| {
            item.needs.contains(&Need::PomodoroCloseLogText)
                && item.spans.iter().any(|span| {
                    span.start == start
                        && span.end == cursor
                        && matches!(span.kind, SpanKind::InteractivePlaceholder)
                })
        });
        if !fires {
            return None;
        }
        return Some(finish_sigil_alias(
            raw_text,
            &candidate,
            start,
            cursor,
            AliasStamp::new(AliasId::WorkLogStar, ".", '*')
                .at("at a Work Log entry start"),
        ));
    }

    if !is_bullet_prefix {
        return None;
    }

    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "*");
    let parsed = super::editor_parse::parse_for_editor_with(
        &candidate,
        &EditorParseOptions::routing_off(),
    );
    if !parsed.spans.iter().any(|span| {
        span.start == start
            && span.end == cursor
            && matches!(
                span.kind,
                SpanKind::InteractivePlaceholder
                    | SpanKind::PomodoroCloseLogIndex
            )
    }) {
        return None;
    }

    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::WorkLogStar, ".", '*')
            .at("at a Work Log bullet start"),
    ))
}

/// Typing `=` after whitespace aliases `~` only where a bare relation sigil
/// would open the Links To picker. Line and bullet starts, code spans, and
/// wikilink fields stay literal. On record note text `=` never aliases `~`.
fn expand_relation_equals_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    if super::record_ref::record_completion_at(
        raw_text,
        start,
        policies.record,
        false,
    )
    .is_some()
    {
        return None;
    }
    if !relation_alias_position_ok(raw_text, start) {
        return None;
    }

    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "~");
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context != super::completion::CompletionContext::RelationTo
        || field.replacement != (start, cursor)
    {
        return None;
    }

    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::Relation, "=", '~').at("after a word"),
    ))
}

fn relation_alias_position_ok(raw_text: &str, alias_start: usize) -> bool {
    sigil_alias_position_ok(raw_text, alias_start, false)
}

/// Spaced `.` and `;` aliases (`@`, `&`, `*`) fire everywhere `=` aliases
/// `~`, except after a bare task checkbox: `- [ ] .` keeps its literal dot
/// while `- [ ] =` still becomes `- [ ] ~`.
fn spaced_alias_position_ok(raw_text: &str, alias_start: usize) -> bool {
    sigil_alias_position_ok(raw_text, alias_start, true)
}

/// Whether the key sits at an item start: every byte from its physical line's
/// start up to `alias_start` is a space or tab, and that line is `lines[0]`
/// of the capture item containing `alias_start`. Bullet markers and
/// checkboxes are not stripped, so `- .` and `- [ ] .` stay literal.
fn item_start_alias_position_ok(raw_text: &str, alias_start: usize) -> bool {
    if alias_start > raw_text.len() || !raw_text.is_char_boundary(alias_start) {
        return false;
    }
    let line_start = raw_text[..alias_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let Some(prefix) = raw_text.get(line_start..alias_start) else {
        return false;
    };
    if !prefix.bytes().all(|byte| byte == b' ' || byte == b'\t') {
        return false;
    }
    let draft = split_capture_draft(raw_text);
    let Some((_, line_index)) = draft.items.iter().find_map(|item| {
        item.lines
            .iter()
            .enumerate()
            .find(|(_, line)| {
                alias_start >= line.raw.start && alias_start <= line.raw.end
            })
            .map(|(line_index, _)| (item, line_index))
    }) else {
        return false;
    };
    line_index == 0
}

fn sigil_alias_position_ok(
    raw_text: &str,
    alias_start: usize,
    strip_checkbox: bool,
) -> bool {
    if alias_start == 0
        || !matches!(
            raw_text.as_bytes().get(alias_start - 1),
            Some(b' ' | b'\t')
        )
    {
        return false;
    }

    let line_start = raw_text[..alias_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let mut prefix = match raw_text.get(line_start..alias_start) {
        Some(prefix) => prefix,
        None => return false,
    };
    prefix = prefix.trim_start_matches([' ', '\t']);
    let bytes = prefix.as_bytes();
    if bytes.len() >= 2
        && matches!(bytes[0], b'-' | b'*' | b'+')
        && matches!(bytes[1], b' ' | b'\t')
    {
        prefix = prefix[1..].trim_start_matches([' ', '\t']);
    }
    if strip_checkbox {
        let (checkbox, rest) =
            super::project_tasks::split_leading_checkbox(prefix);
        if checkbox.is_some() {
            prefix = rest.trim_start_matches([' ', '\t']);
        }
    }
    if prefix.trim().is_empty()
        || prefix.bytes().filter(|byte| *byte == b'`').count() % 2 != 0
    {
        return false;
    }
    true
}

fn wikilink_claims(candidate: &str, cursor: usize) -> bool {
    crate::native::capture_links::completion_field_at(
        candidate,
        cursor,
        String::new(),
    )
    .is_some()
        || crate::native::capture_task_wikilinks::completion_field_at(
            candidate,
            cursor,
            "mac_inbox.md",
        )
        .is_some()
}

/// Typing `=` right after `~` flips a Links To relation into Linked From;
/// typing it after `~~` flips back to Links To. Both candidates are checked by
/// Bob's ordinary completion grammar, so `~~=` only becomes `~` where that
/// leaves an empty `RelationTo` field.
fn expand_relation_flip_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    if start == 0 || !raw_text.is_char_boundary(start) {
        return None;
    }
    let bytes = raw_text.as_bytes();
    match bytes.get(start - 1) {
        Some(b'~') => {
            if start >= 2 && matches!(bytes.get(start - 2), Some(b'~')) {
                let remove_start = start - 1;
                let mut candidate = raw_text.to_string();
                candidate.replace_range(remove_start..cursor, "");
                let candidate_cursor = cursor - 2;
                if wikilink_claims(&candidate, candidate_cursor) {
                    return None;
                }
                let field = super::completion::completion_field_at(
                    &candidate,
                    candidate_cursor,
                )?;
                if field.context
                    != super::completion::CompletionContext::RelationTo
                    || field.replacement != (start - 2, candidate_cursor)
                {
                    return None;
                }
                return Some(finish_relation_double_flip_alias(
                    raw_text,
                    &candidate,
                    remove_start,
                    cursor,
                    candidate_cursor,
                ));
            }
            let mut candidate = raw_text.to_string();
            candidate.replace_range(start..cursor, "~");
            if wikilink_claims(&candidate, cursor) {
                return None;
            }
            let field =
                super::completion::completion_field_at(&candidate, cursor)?;
            if field.context
                != super::completion::CompletionContext::RelationFrom
                || field.replacement != (start - 1, cursor)
            {
                return None;
            }
            Some(finish_sigil_alias(
                raw_text,
                &candidate,
                start,
                cursor,
                AliasStamp::new(AliasId::RelationFlip, "=", '~'),
            ))
        }
        _ => None,
    }
}

fn finish_relation_double_flip_alias(
    raw_text: &str,
    candidate: &str,
    edit_start: usize,
    cursor: usize,
    candidate_cursor: usize,
) -> DraftRewrite {
    let edits = vec![TextEdit {
        start: edit_start,
        end: cursor,
        replacement: String::new(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    debug_assert_eq!(text, candidate);
    DraftRewrite {
        rule: Some(RewriteRule::ExpandSigilAlias),
        edits,
        text,
        cursor: Some(candidate_cursor),
        summary: Some("Typed ~ for ~~=".to_string()),
        notices: Vec::new(),
        alias: Some(AliasStamp::new(AliasId::RelationFlip, "=", '~')),
    }
}

/// Typing `,` where `+` would open a Parent Task picker aliases it to `+`.
/// A comma glued to a complete `@route:id` / `@route^id` marker is claimed
/// earlier by `switch_block_id_separator`. A comma glued to the end of a
/// complete target-run member instead becomes
/// ` +`, advancing to the next target without changing the capture grammar.
fn expand_parent_task_comma_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    token: Token<'_>,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    if token.end != cursor {
        return None;
    }

    // A comma after a picked `<` source starts the next, vault-wide source
    // picker. Keep the existing marker intact and insert the intentional
    // ` +` selector after it.
    if merge_in_source_slot_owns(raw_text, start) {
        return expand_merge_in_source_comma_alias(raw_text, start, cursor);
    }

    // On record note text `,` never yields `parent_task`: after whitespace it
    // becomes `+` with the `record_ref` id where the record probe claims
    // `record_ref` at the swapped position, and every other comma (glued
    // `hello,`, `+stem,`, `@album,`) stays literal.
    let mut swapped = raw_text.to_string();
    swapped.replace_range(start..cursor, "+");
    if let Some(super::record_ref::RecordCompletionClaim::Ref { .. }) =
        super::record_ref::record_completion_at(
            &swapped,
            cursor,
            policies.record,
            false,
        )
    {
        return Some(finish_sigil_alias(
            raw_text,
            &swapped,
            start,
            cursor,
            AliasStamp::new(AliasId::RecordRef, ",", '+')
                .at("on a record note"),
        ));
    }
    if super::record_ref::record_completion_at(
        raw_text,
        start,
        policies.record,
        false,
    )
    .is_some()
    {
        return None;
    }

    // In-place forms are accepted only when replacing the comma with `+`
    // opens the ordinary note-scoped task picker or a whole-token parent
    // picker. This keeps commas in prose, names, and close/start lists literal.
    if let Some(field) =
        super::completion::completion_field_at(&swapped, cursor)
    {
        use super::completion::CompletionContext;
        let allowed = match field.context {
            CompletionContext::Task => field.replacement.0 == cursor,
            CompletionContext::TaskParent => {
                field.replacement == (start, cursor)
            }
            _ => false,
        };
        if allowed {
            // Only the note-scoped picker follows a route directly.
            let position = if field.context == CompletionContext::Task {
                "right after a route"
            } else {
                "after a word"
            };
            return Some(finish_sigil_alias(
                raw_text,
                &swapped,
                start,
                cursor,
                AliasStamp::new(AliasId::ParentTask, ",", '+').at(position),
            ));
        }
    }

    // A glued comma may continue a run only when the editor parser identifies
    // a complete target member ending exactly before it. Transfer slots and
    // drawer suffixes have different span kinds and cannot pass this gate.
    if token.start >= start {
        return None;
    }
    let mut stripped = raw_text.to_string();
    stripped.replace_range(start..cursor, "");
    let parsed = parse_for_editor(&stripped);
    if !parsed.spans.iter().any(|span| {
        span.end == start
            && matches!(
                span.kind,
                SpanKind::SubBulletBlockId
                    | SpanKind::TaskToggleBlockId
                    | SpanKind::TaskToggleExplicitToggle
            )
    }) {
        return None;
    }

    let mut continued = raw_text.to_string();
    continued.replace_range(start..cursor, " +");
    let continued_cursor = start + 2;
    let field =
        super::completion::completion_field_at(&continued, continued_cursor)?;
    if field.context != super::completion::CompletionContext::TaskParent
        || field.replacement != (start + 1, continued_cursor)
    {
        return None;
    }

    let edits = vec![TextEdit {
        start,
        end: cursor,
        replacement: " +".to_string(),
    }];
    Some(DraftRewrite {
        rule: Some(RewriteRule::ExpandSigilAlias),
        edits,
        text: continued,
        cursor: Some(continued_cursor),
        summary: Some("Typed + for ,".to_string()),
        notices: Vec::new(),
        alias: Some(AliasStamp::new(AliasId::NextParent, ",", '+')),
    })
}

fn merge_in_source_slot_owns(raw_text: &str, position: usize) -> bool {
    let draft = split_capture_draft(raw_text);
    draft.items.iter().any(|item| {
        let Some(parent) = item.lines.first() else {
            return false;
        };
        if position < parent.raw.start || position > parent.raw.end {
            return false;
        }
        match super::merge_in::scan_merge_in_line(
            &parent.raw,
            raw_text,
            item.lines.len() > 1,
        ) {
            super::merge_in::MergeInScan::Valid { arrow, .. }
            | super::merge_in::MergeInScan::Incomplete { arrow, .. } => {
                position >= arrow.end
            }
            super::merge_in::MergeInScan::Invalid { .. } => {
                tokenize_with_spans(parent.raw.text)
                    .into_iter()
                    .find(|token| token.text == "<")
                    .is_some_and(|arrow| {
                        position >= parent.raw.start + arrow.end
                    })
            }
            super::merge_in::MergeInScan::Unclaimed
            | super::merge_in::MergeInScan::Escaped { .. } => false,
        }
    })
}

fn expand_merge_in_source_comma_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    let mut without_comma = raw_text.to_string();
    without_comma.replace_range(start..cursor, "");
    let draft = split_capture_draft(&without_comma);
    let source_ends_here = draft.items.iter().any(|item| {
        let Some(parent) = item.lines.first() else {
            return false;
        };
        if start < parent.raw.start || start > parent.raw.end {
            return false;
        }
        matches!(
            super::merge_in::scan_merge_in_line(
                &parent.raw,
                &without_comma,
                item.lines.len() > 1,
            ),
            super::merge_in::MergeInScan::Valid { sources, .. }
                if sources.iter().any(|source| source.end == start)
        )
    });
    if !source_ends_here {
        return None;
    }

    let mut continued = raw_text.to_string();
    continued.replace_range(start..cursor, " +");
    let continued_cursor = start + 2;
    let field =
        super::completion::completion_field_at(&continued, continued_cursor)?;
    if field.context != super::completion::CompletionContext::TaskParent
        || field.replacement != (start + 1, continued_cursor)
    {
        return None;
    }

    Some(DraftRewrite {
        rule: Some(RewriteRule::ExpandSigilAlias),
        edits: vec![TextEdit {
            start,
            end: cursor,
            replacement: " +".to_string(),
        }],
        text: continued,
        cursor: Some(continued_cursor),
        summary: Some("Typed + for ,".to_string()),
        notices: Vec::new(),
        alias: Some(AliasStamp::new(AliasId::NextParent, ",", '+')),
    })
}

/// Typing `key` at an empty item start aliases `@` only where a bare `@`
/// would open route completion. The physical line must otherwise be empty
/// (spaces or tabs may follow the caret); later lines of the same item, such
/// as child bullets, may exist. A continuation line, `key` before existing
/// title text, and any item start where the swapped `@` would not open
/// `Route` stay literal. This path only asks the lexical completion grammar
/// for the replacement field and does no vault I/O.
fn expand_item_start_route_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    key: &str,
) -> Option<DraftRewrite> {
    if !item_start_alias_position_ok(raw_text, start) {
        return None;
    }
    let line_end = raw_text[cursor..]
        .find('\n')
        .map_or(raw_text.len(), |index| cursor + index);
    let suffix = raw_text.get(cursor..line_end)?;
    if !suffix.bytes().all(|byte| byte == b' ' || byte == b'\t') {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "@");
    if wikilink_claims(&candidate, cursor) {
        return None;
    }
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context != super::completion::CompletionContext::Route
        || field.replacement != (cursor, cursor)
    {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::RouteItemStart, key, '@')
            .at("at an item start"),
    ))
}

/// Typing `key` at an empty item start aliases `#` only where a bare `#`
/// would open the task-type menu. The physical line may end at the caret or
/// have a space or tab immediately after it; later text after that separator
/// stays in place. Later lines of the same item, such as child bullets, may
/// exist. A continuation line, glued suffix, and any item start where the
/// swapped `#` would not open `task_type` stay literal. This path only asks
/// the lexical completion grammar for the replacement field and does no
/// vault I/O.
fn expand_item_start_hash_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    key: &str,
) -> Option<DraftRewrite> {
    if !item_start_alias_position_ok(raw_text, start) {
        return None;
    }
    let line_end = raw_text[cursor..]
        .find('\n')
        .map_or(raw_text.len(), |index| cursor + index);
    let suffix = raw_text.get(cursor..line_end)?;
    if suffix
        .as_bytes()
        .first()
        .is_some_and(|byte| !matches!(byte, b' ' | b'\t'))
    {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "#");
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    if field.context != super::completion::CompletionContext::TaskType
        || field.replacement != (start, cursor)
    {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        AliasStamp::new(AliasId::HashItemStart, key, '#')
            .at("at an item start"),
    ))
}

/// Typing `/` where a real `#` would open a completion menu swaps that byte
/// to `#`. A `/` with only whitespace before it on its physical line stays
/// literal, including at an empty item start. A `/` also stays
/// literal where bob reads it as part of a field (Go To, the `=/` split,
/// wikilink note paths, `@@` routes, section and Pomodoro names), and when it
/// is glued to a single-`@` album route (`@eat/` keeps the record route). The
/// candidate is checked by the ordinary completion grammar: wikilink
/// headings first, then the marker grammar's `#` menus.
///
/// Typing `\` where a bare `%` would open the directive menu swaps that byte
/// to `%` instead (see [`expand_directive_alias`]). At an empty item start
/// the same key becomes `#` first (see [`expand_item_start_hash_alias`]).
fn expand_hash_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
    policies: RewritePolicies<'_>,
) -> Option<DraftRewrite> {
    if let Some(route) = slash_route_may_need_album_policy(raw_text, cursor)
        && policies
            .record
            .is_some_and(|policy| policy.is_album_route(&route))
    {
        return None;
    }
    // A mid-line `/` on record note text stays literal. The first-level
    // `- /` spelling is the record section menu alias and may pass this
    // guard, but no other record-owned marker does.
    if super::record_ref::record_completion_at(
        raw_text,
        start,
        policies.record,
        false,
    )
    .is_some()
        && !super::record_ref::record_section_slash_alias_at(
            raw_text,
            cursor,
            policies.record,
        )
    {
        return None;
    }
    let line_start = raw_text[..start].rfind('\n').map_or(0, |index| index + 1);
    if raw_text
        .get(line_start..start)
        .is_some_and(|prefix| prefix.chars().all(|c| c == ' ' || c == '\t'))
    {
        return None;
    }
    if tokenize_with_spans(raw_text)
        .into_iter()
        .all(|token| token.end != cursor)
    {
        return None;
    }
    if crate::native::capture_links::completion_field_at(
        raw_text,
        cursor,
        String::new(),
    )
    .is_some()
    {
        return None;
    }
    if let Some(raw_field) =
        super::completion::completion_field_at(raw_text, cursor)
    {
        // Block-ID queries are exempt: an ID can never contain `/`, so
        // there the `/` is only a stray query byte.
        use super::completion::CompletionContext;
        if !matches!(
            raw_field.context,
            CompletionContext::Task
                | CompletionContext::TaskBlockId
                | CompletionContext::PomodoroBlockId
        ) {
            return None;
        }
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "#");
    if super::record_ref::record_section_completion_at(
        &candidate,
        cursor,
        policies.record,
    )
    .is_some_and(|section| cursor.checked_sub(1) == Some(section.replacement.0))
    {
        return Some(finish_sigil_alias(
            raw_text,
            &candidate,
            start,
            cursor,
            hash_alias_stamp(raw_text, start, cursor),
        ));
    }
    if let Some(field) = crate::native::capture_links::completion_field_at(
        &candidate,
        cursor,
        String::new(),
    ) {
        use super::completion::CompletionContext;
        if field.context == CompletionContext::WikilinkHeading
            && field.replacement.0 == cursor
        {
            return Some(finish_sigil_alias(
                raw_text,
                &candidate,
                start,
                cursor,
                hash_alias_stamp(raw_text, start, cursor),
            ));
        }
        return None;
    }
    let field = super::completion::completion_field_at_with(
        &candidate,
        cursor,
        policies.notebook,
    )?;
    use super::completion::CompletionContext;
    let allowed = match field.context {
        CompletionContext::TaskType | CompletionContext::Drawer => {
            field.replacement == (start, cursor)
        }
        // A `/` at a first-level bullet start in a notebook body becomes
        // `#` exactly where the section menu opens. The replacement covers
        // only the selector after `#`, so `replacement.0 == cursor` proves
        // the caret sits right after the new `#`. Under a notebook note no
        // section field opens, so the alias stays literal there.
        CompletionContext::NotebookSectionBullet => {
            field.replacement.0 == cursor
        }
        CompletionContext::Section
        | CompletionContext::PomodoroName
        | CompletionContext::PomodoroSplitType
        | CompletionContext::PomodoroMergeDest => field.replacement.0 == cursor,
        CompletionContext::PomodoroPastName => {
            field.replacement.0 == cursor
                || field.replacement == (start, cursor)
        }
        CompletionContext::PomodoroStartName => {
            field.replacement.0 == cursor
                || field.replacement == (start, cursor)
        }
        _ => false,
    };
    if !allowed {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        hash_alias_stamp(raw_text, start, cursor),
    ))
}

/// Typing `\` where a bare `%` would open the directive menu swaps that byte
/// to `%`. A `\` with only whitespace before it on its physical line never
/// becomes `%`; that line-start guard is why this lane cannot overlap the
/// item-start `#` alias (see [`expand_item_start_hash_alias`]), which runs
/// first. A continuation-line `\` and a `\` typed in front of existing title
/// text (including `\#fix`) keep their escape; the item-start `@` alias is
/// `.` (see [`expand_item_start_route_alias`]). Keys glued to a word,
/// doubled after another `\`, mid-line with body text after the caret,
/// after `|`, in template drafts, and no-cursor calls stay
/// literal too: the swapped `%` must open a bare-`%` directive field at the
/// caret for the alias to fire. Close and past Work Log entries alias
/// because `%c` nests under those entries.
fn expand_directive_alias(
    raw_text: &str,
    start: usize,
    cursor: usize,
) -> Option<DraftRewrite> {
    let line_start = raw_text[..start].rfind('\n').map_or(0, |index| index + 1);
    if raw_text
        .get(line_start..start)
        .is_some_and(|prefix| prefix.chars().all(|c| c == ' ' || c == '\t'))
    {
        return None;
    }
    if tokenize_with_spans(raw_text)
        .into_iter()
        .all(|token| token.end != cursor)
    {
        return None;
    }
    if raw_text.as_bytes().get(start.checked_sub(1)?) == Some(&b'\\') {
        return None;
    }
    let mut candidate = raw_text.to_string();
    candidate.replace_range(start..cursor, "%");
    let field = super::completion::completion_field_at(&candidate, cursor)?;
    use super::completion::CompletionContext;
    if field.context != CompletionContext::Directive
        || field.replacement != (start, cursor)
    {
        return None;
    }
    Some(finish_sigil_alias(
        raw_text,
        &candidate,
        start,
        cursor,
        directive_alias_stamp(raw_text, start),
    ))
}

/// Stamp a `\` -> `%` alias. The position phrase is `after a word` only when
/// the key follows a space or tab with body text before that space; a bare
/// bullet marker (`-`, `*`, `+`) does not count as body text.
fn directive_alias_stamp(raw_text: &str, start: usize) -> AliasStamp {
    let stamp = AliasStamp::new(AliasId::DirectiveMenu, "\\", '%');
    if !matches!(
        start
            .checked_sub(1)
            .and_then(|index| raw_text.as_bytes().get(index)),
        Some(b' ' | b'\t')
    ) {
        return stamp;
    }
    let line_start = raw_text[..start].rfind('\n').map_or(0, |index| index + 1);
    let before_key = raw_text.get(line_start..start - 1).unwrap_or("");
    let mut body = before_key.trim_start_matches([' ', '\t']);
    // A bullet marker is structure, not body text: a bare marker, or a
    // marker plus whitespace, never counts.
    for marker in ['-', '*', '+'] {
        if let Some(rest) = body.strip_prefix(marker)
            && (rest.is_empty() || rest.starts_with([' ', '\t']))
        {
            body = rest.trim_start_matches([' ', '\t']);
            break;
        }
    }
    if body.trim().is_empty() {
        return stamp;
    }
    stamp.at("after a word")
}

/// Stamp a `/` -> `#` alias. The position phrase describes only what
/// the key itself is attached to: a space or tab before it reads `after a
/// word`, a route glued to it reads `right after a route`, and anything else
/// gets no phrase.
fn hash_alias_stamp(raw_text: &str, start: usize, cursor: usize) -> AliasStamp {
    let stamp = AliasStamp::new(AliasId::HashMenu, "/", '#');
    let glued_route = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)
        .and_then(|token| token.text.get(..start.checked_sub(token.start)?))
        .and_then(|prefix| prefix.strip_prefix('@'))
        .is_some_and(is_route_token);
    let before = start
        .checked_sub(1)
        .and_then(|index| raw_text.as_bytes().get(index));
    stamp.at_optional(match before {
        Some(b' ' | b'\t') => Some("after a word"),
        _ if glued_route => Some("right after a route"),
        _ => None,
    })
}

fn finish_sigil_alias(
    raw_text: &str,
    candidate: &str,
    start: usize,
    cursor: usize,
    stamp: AliasStamp,
) -> DraftRewrite {
    let replacement = stamp.sigil.to_string();
    let edits = vec![TextEdit {
        start,
        end: cursor,
        replacement: replacement.clone(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    debug_assert_eq!(text, candidate);
    DraftRewrite {
        rule: Some(RewriteRule::ExpandSigilAlias),
        edits,
        text,
        cursor: Some(cursor),
        summary: Some(format!("Typed {} for {}", stamp.sigil, stamp.key)),
        notices: Vec::new(),
        alias: Some(stamp),
    }
}

fn absorb_bare_declaration(
    raw_text: &str,
    cursor: Option<usize>,
) -> DraftRewrite {
    let draft = split_capture_draft(raw_text);
    let item_outcomes: Vec<EditorItemOutcome<'_>> =
        draft.items.iter().map(parse_editor_item).collect();

    let mut occurrences: Vec<DeclarationOccurrence<'_>> = draft
        .declarations
        .iter()
        .map(|declaration| DeclarationOccurrence {
            token: declaration.token,
            owner_item: None,
        })
        .collect();
    for (item_index, outcome) in item_outcomes.iter().enumerate() {
        for declaration in &outcome.declarations {
            occurrences.push(DeclarationOccurrence {
                token: declaration.token,
                owner_item: Some(item_index),
            });
        }
    }
    occurrences.sort_by_key(|occurrence| occurrence.token.start);

    // A `>` transfer never absorbs `@@` — its destination is not a
    // declaration payload — so a bare `@@` on the transfer's own line is
    // refused here. Transfer items surface no declarations, so the normal
    // selection below cannot see these tokens.
    if let Some(rewrite) = transfer_bare_at_at_notice(
        &draft,
        &item_outcomes,
        &occurrences,
        raw_text,
        cursor,
    ) {
        return rewrite;
    }

    let Some(selected_index) = select_bare_declaration(&occurrences, cursor)
    else {
        return unchanged_rewrite(raw_text, cursor, Vec::new());
    };

    if let Some(item_index) = occurrences[selected_index].owner_item {
        match item_outcomes[item_index]
            .item
            .local_destination_markers
            .as_slice()
        {
            [] => {
                // A `%n` Pomodoro-note item owns no local destination
                // marker, but a bare `@@` still cannot absorb it.
                if item_outcomes[item_index].item.mode
                    == EditorMode::PomodoroNote
                {
                    return unchanged_rewrite(
                        raw_text,
                        cursor,
                        vec![format!(
                            "@@ cannot take a Pomodoro note: leave %n on this item, or delete it"
                        )],
                    );
                }
            }
            [marker] => {
                return match classify_local_marker(marker) {
                    LocalMarkerAbsorbability::Absorbable(payload) => {
                        finish_absorption(
                            raw_text,
                            cursor,
                            &draft,
                            &occurrences,
                            selected_index,
                            RewriteRule::AbsorbLocalMarker,
                            &payload,
                            Some((marker.start, marker.end)),
                            absorb_local_marker_summary(&marker.text, &payload),
                        )
                    }
                    LocalMarkerAbsorbability::NonAbsorbable => {
                        unchanged_rewrite(
                            raw_text,
                            cursor,
                            vec![non_absorbable_marker_notice(
                                marker,
                                &item_outcomes[item_index].item,
                            )],
                        )
                    }
                };
            }
            // Rule A6: two or more local markers already put the draft in a
            // duplicate-marker error state that `capture-parse` reports. A
            // target run is the one exception: its members share one route
            // slot, so the run gets the existing non-absorbable-marker
            // notice instead of the silent no-op.
            _ => {
                let item = &item_outcomes[item_index].item;
                if !item.targets.is_empty()
                    && let Some(marker) = item.local_destination_markers.first()
                {
                    return unchanged_rewrite(
                        raw_text,
                        cursor,
                        vec![non_absorbable_marker_notice(marker, item)],
                    );
                }
                return unchanged_rewrite(raw_text, cursor, Vec::new());
            }
        }
    }

    // Source 2: the draft's one other declaration token, when it carries a
    // payload of its own.
    let others: Vec<usize> = (0..occurrences.len())
        .filter(|&index| index != selected_index)
        .collect();
    if let [other_index] = others[..] {
        let other_token = occurrences[other_index].token;
        if other_token.text != "@@" {
            let payload = other_token.text["@@".len()..].to_string();
            return finish_absorption(
                raw_text,
                cursor,
                &draft,
                &occurrences,
                selected_index,
                RewriteRule::AbsorbDeclaration,
                &payload,
                None,
                absorb_declaration_summary(&payload),
            );
        }
    }

    unchanged_rewrite(raw_text, cursor, Vec::new())
}

/// Typing the other task-ID sigil, or a glued `.`, immediately after a
/// complete ` :id` / ` ^id` on a list or project-note task bullet switches
/// the marker and consumes the trigger. A lone sigil is left for its existing
/// alias. The candidate is reparsed so ordinary prose that happens to end in
/// a task-ID-shaped token is never rewritten.
fn switch_task_bullet_id_separator(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    let token = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)?;
    let trigger = *token.text.as_bytes().last()?;
    let current = token.text.get(..token.text.len().checked_sub(1)?)?;
    let TaskIdLex::Valid { sigil, id } = lex_project_task_id(current)? else {
        return None;
    };
    let new_sigil = match trigger {
        b':' => ':',
        b'^' => '^',
        b'.' if sigil == ':' => '^',
        b'.' => ':',
        _ => return None,
    };
    if sigil == new_sigil {
        return None;
    }
    let replacement = format!("{new_sigil}{id}");
    let mut candidate = String::with_capacity(raw_text.len() - 1);
    candidate.push_str(&raw_text[..token.start]);
    candidate.push_str(&replacement);
    candidate.push_str(&raw_text[token.end..]);
    if !candidate_selects_task_bullet_id(
        &candidate,
        token.start,
        token.start + replacement.len(),
        id.as_str(),
        new_sigil,
    ) {
        return None;
    }
    let edits = vec![TextEdit {
        start: token.start,
        end: token.end,
        replacement: replacement.clone(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    Some(DraftRewrite {
        rule: Some(RewriteRule::SwitchBlockIdSeparator),
        edits,
        text,
        cursor: Some(token.start + replacement.len()),
        summary: Some(format!("Changed {current} to {replacement}")),
        notices: Vec::new(),
        alias: None,
    })
}

fn candidate_selects_task_bullet_id(
    candidate: &str,
    start: usize,
    end: usize,
    id: &str,
    sigil: char,
) -> bool {
    let draft = split_capture_draft(candidate);
    let Some(item) = draft.items.iter().find(|item| {
        item.lines
            .iter()
            .any(|line| line.raw.start <= start && end <= line.raw.end)
    }) else {
        return false;
    };
    let Some(position) = item
        .lines
        .iter()
        .position(|line| line.raw.start <= start && end <= line.raw.end)
    else {
        return false;
    };
    let parsed = parse_editor_item(item).item;
    if !parsed.diagnostics.is_empty() {
        return false;
    }
    if item.list.is_some() {
        let expected_mode = if sigil == ':' {
            EditorMode::PomodoroTask
        } else {
            EditorMode::Task
        };
        return item.list.as_ref().is_some_and(|list| {
            list.kind == ListKind::Tasks && !list.ownerless
        }) && parsed.mode == expected_mode
            && parsed.block_id.as_deref() == Some(id);
    }
    if position == 0
        || !matches!(
            parsed.mode,
            EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
        )
    {
        return false;
    }
    let has_id = parsed.spans.iter().any(|span| {
        span.kind == SpanKind::ProjectTaskBlockId
            && (span.start, span.end) == (start + 1, end)
    });
    let has_link = parsed.spans.iter().any(|span| {
        span.kind == SpanKind::ProjectTaskLinkMarker && span.start == start
    });
    has_id && has_link == (sigil == ':')
}

/// Typing `^` immediately after a complete plain `@route:id` or `@route+id`,
/// `:` after `@route^id` or `@route+id`, `+` after `@route:id`, `.` after
/// `@route:id` / `@route^id`, or `,` after either marker consumes that trigger
/// and switches the separator. A glued `.` after `@route+id` acts as `^`,
/// and later dots toggle `^` ↔ `:`. A glued `,` acts like `+`; after
/// `@route+id` it falls through to the next-parent continuation. Typing `:`
/// right after a sealed
/// `@route^id@` gives `@route:id@`, and `^` after `@route:id@` gives
/// `@route^id@`; glued `.` follows the same sealed transition. The token must
/// end at `cursor`; the stripped remainder must be the line's selected
/// destination marker, complete, and free of `#`/`=`/`!` suffixes. The same
/// separator, or `+`, after a seal stays literal.
fn switch_block_id_separator(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    let token = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)?;
    let trigger = *token.text.as_bytes().last()?;
    let stripped_end = token.end - 1;
    if stripped_end <= token.start || !raw_text.is_char_boundary(stripped_end) {
        return None;
    }
    let token_start = token.start;
    let token_end = token.end;
    let stripped = &raw_text[token_start..stripped_end];
    let (separator, route, id, sealed) = plain_block_id_parts(stripped)?;
    let trigger_char = match trigger {
        b':' => ':',
        b'^' => '^',
        b'+' => '+',
        b',' => '+',
        b'.' => match separator {
            ':' => '^',
            '^' => ':',
            // After `@route+id` a glued `.` acts as `^`; later dots toggle
            // `^` ↔ `:` through the existing rule.
            '+' => '^',
            _ => unreachable!("plain block ID separators are validated"),
        },
        _ => return None,
    };
    let eligible = match trigger_char {
        // After a seal only the other sealed separator switches; the
        // same separator (or `+`) stays literal.
        ':' => matches!(separator, '^' | '+') && (!sealed || separator == '^'),
        '^' => matches!(separator, ':' | '+') && (!sealed || separator == ':'),
        // `+` after `@route^id` switches to `@route+id`, like every other
        // separator. `+` after a sealed marker stays literal.
        '+' => matches!(separator, ':' | '^') && !sealed,
        _ => false,
    };
    if !eligible {
        return None;
    }

    // Transfer slots (`>` sources and destinations) only take `+id`:
    // typing `+` after `@route:id` or `@route^id` there switches to the
    // transfer spelling. `:`/`^` triggers stay literal (they would break
    // the transfer), and the ordinary marker check below declines them.
    if !sealed
        && trigger_char == '+'
        && matches!(separator, ':' | '^')
        && let Some(rewrite) = switch_transfer_block_id_separator(
            raw_text,
            token_start,
            token_end,
            stripped,
            route,
            id,
        )
    {
        return Some(rewrite);
    }

    // Once a source already uses `+id`, `:` and `^` are literal. Checking
    // the marker with its trigger removed preserves the merge-in claim while
    // leaving those characters untouched.
    if trigger_char != '+'
        && merge_in_source_token_after_removing_trigger(
            raw_text,
            token_start,
            token_end,
            stripped,
        )
    {
        return None;
    }

    let mut candidate = String::with_capacity(raw_text.len() - 1);
    candidate.push_str(&raw_text[..stripped_end]);
    candidate.push_str(&raw_text[token_end..]);
    if trigger == b'.' {
        let draft = split_capture_draft(&candidate);
        let transfer_claims_marker = draft.items.iter().any(|item| {
            item.lines.iter().any(|line| {
                if !(line.raw.start <= token_start
                    && stripped_end <= line.raw.end)
                {
                    return false;
                }
                matches!(
                    super::transfer::scan_transfer_line(
                        &line.raw,
                        &candidate,
                        item.lines.len() > 1,
                    ),
                    super::transfer::TransferScan::Valid { .. }
                        | super::transfer::TransferScan::Incomplete { .. }
                        | super::transfer::TransferScan::Invalid { .. }
                )
            })
        });
        if transfer_claims_marker {
            return None;
        }
    }
    if !candidate_selects_plain_marker(
        &candidate,
        token_start,
        stripped_end,
        stripped,
        separator,
        sealed,
        trigger_char,
        route,
        id,
    ) {
        return None;
    }

    let replacement = if sealed {
        format!("@{route}{trigger_char}{id}@")
    } else {
        format!("@{route}{trigger_char}{id}")
    };
    let summary = format!("Changed {stripped} to {replacement}");
    let edits = vec![TextEdit {
        start: token_start,
        end: token_end,
        replacement: replacement.clone(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    Some(DraftRewrite {
        rule: Some(RewriteRule::SwitchBlockIdSeparator),
        edits,
        text,
        cursor: Some(token_start + replacement.len()),
        summary: Some(summary),
        notices: Vec::new(),
        alias: None,
    })
}

/// Typing `+` after `@route:id` or `@route^id` in a transfer source or
/// destination slot switches to `@route+id`. Eligibility is decided on the
/// switched draft (same length: one separator swaps for another): the token
/// must land exactly on a transfer source or destination there. Anything
/// else — prose, ordinary markers, partial destinations that stay partial
/// — falls through to the ordinary marker check.
fn switch_transfer_block_id_separator(
    raw_text: &str,
    token_start: usize,
    token_end: usize,
    stripped: &str,
    route: &str,
    id: &str,
) -> Option<DraftRewrite> {
    let switched_marker = format!("@{route}+{id}");
    let mut switched = String::with_capacity(raw_text.len());
    switched.push_str(raw_text.get(..token_start)?);
    switched.push_str(&switched_marker);
    switched.push_str(raw_text.get(token_end..)?);
    let switched_end = token_start + switched_marker.len();
    let draft = split_capture_draft(&switched);
    for item in &draft.items {
        for line in &item.lines {
            if !(line.raw.start <= token_start && switched_end <= line.raw.end)
            {
                continue;
            }
            let merge_scan = super::merge_in::scan_merge_in_line(
                &line.raw,
                &switched,
                item.lines.len() > 1,
            );
            let (merge_claimed, merge_covers) = match merge_scan {
                super::merge_in::MergeInScan::Valid { sources, .. }
                | super::merge_in::MergeInScan::Incomplete {
                    sources, ..
                } => (
                    true,
                    sources.iter().any(|source| {
                        source.start == token_start
                            && source.end == switched_end
                    }),
                ),
                super::merge_in::MergeInScan::Unclaimed => (false, false),
                super::merge_in::MergeInScan::Escaped { .. }
                | super::merge_in::MergeInScan::Invalid { .. } => (true, false),
            };
            if merge_covers {
                let summary =
                    format!("Changed {stripped} to {switched_marker}");
                let edits = vec![TextEdit {
                    start: token_start,
                    end: token_end,
                    replacement: switched_marker.clone(),
                }];
                let text = apply_text_edits(raw_text, &edits);
                return Some(DraftRewrite {
                    rule: Some(RewriteRule::SwitchBlockIdSeparator),
                    edits,
                    text,
                    cursor: Some(token_start + switched_marker.len()),
                    summary: Some(summary),
                    notices: Vec::new(),
                    alias: None,
                });
            }
            if merge_claimed {
                continue;
            }
            let scan = super::transfer::scan_transfer_line(
                &line.raw,
                &switched,
                item.lines.len() > 1,
            );
            let covers = match scan {
                super::transfer::TransferScan::Valid {
                    sources,
                    destination,
                    ..
                } => {
                    sources.iter().any(|source| {
                        source.start == token_start
                            && source.end == switched_end
                    }) || (destination.start == token_start
                        && destination.end == switched_end)
                }
                _ => false,
            };
            if covers {
                let summary =
                    format!("Changed {stripped} to {switched_marker}");
                let edits = vec![TextEdit {
                    start: token_start,
                    end: token_end,
                    replacement: switched_marker.clone(),
                }];
                let text = apply_text_edits(raw_text, &edits);
                return Some(DraftRewrite {
                    rule: Some(RewriteRule::SwitchBlockIdSeparator),
                    edits,
                    text,
                    cursor: Some(token_start + switched_marker.len()),
                    summary: Some(summary),
                    notices: Vec::new(),
                    alias: None,
                });
            }
        }
    }
    None
}

fn merge_in_source_token_after_removing_trigger(
    raw_text: &str,
    token_start: usize,
    token_end: usize,
    stripped: &str,
) -> bool {
    let mut probe = raw_text.to_string();
    probe.replace_range(token_start..token_end, stripped);
    let expected_end = token_start + stripped.len();
    let draft = split_capture_draft(&probe);
    draft.items.iter().any(|item| {
        item.lines.iter().enumerate().any(|(index, line)| {
            if !(line.raw.start <= token_start && expected_end <= line.raw.end)
            {
                return false;
            }
            matches!(
                super::merge_in::scan_merge_in_line(
                    &line.raw,
                    &probe,
                    item.lines.len() > 1,
                ),
                super::merge_in::MergeInScan::Valid { sources, .. }
                    | super::merge_in::MergeInScan::Incomplete { sources, .. }
                    if sources.iter().any(|source| {
                        source.start == token_start
                            && source.end == expected_end
                    })
            ) && index == 0
        })
    })
}

/// Typing `|` (or `||`) after whitespace that follows a relation token
/// glues the pipe(s) to the token, so `~note:id |` becomes `~note:id|`
/// and `~note:id ||` becomes `~note:id||`. Only the whitespace-delimited
/// `|` / `||` token ending at `cursor` is examined. The run before it
/// must be non-empty horizontal whitespace (spaces or tabs, never
/// a newline) with a non-whitespace byte on the same physical line before
/// it. Eligibility is delegated to the completion grammar: the run is
/// deleted only when the glued draft offers a `relation_label` field whose
/// replacement starts where the run did. Without a cursor the rule is
/// skipped, matching `switch_block_id_separator`.
fn attach_relation_label(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    let token = tokenize_with_spans(raw_text)
        .into_iter()
        .find(|token| token.end == cursor)?;
    if token.text != "|" && token.text != "||" {
        return None;
    }
    let pipe = token.start;
    let mut run_start = pipe;
    while run_start > 0
        && matches!(raw_text.as_bytes()[run_start - 1], b' ' | b'\t')
    {
        run_start -= 1;
    }
    if run_start == pipe || !raw_text.is_char_boundary(run_start) {
        return None;
    }
    if !raw_text[..run_start]
        .chars()
        .next_back()
        .is_some_and(|before| !before.is_whitespace())
    {
        return None;
    }
    let mut candidate = String::with_capacity(raw_text.len());
    candidate.push_str(&raw_text[..run_start]);
    candidate.push_str(&raw_text[pipe..]);
    let candidate_cursor = cursor - (pipe - run_start);
    let field =
        super::completion::completion_field_at(&candidate, candidate_cursor)?;
    if field.context != super::completion::CompletionContext::RelationLabel
        || field.replacement.0 != run_start
    {
        return None;
    }
    let (token_start, ..) =
        super::completion::relation_label_token_at(&candidate, run_start)?;
    let token_text = candidate.get(token_start..run_start)?;
    let edits = vec![TextEdit {
        start: run_start,
        end: pipe,
        replacement: String::new(),
    }];
    let text = apply_text_edits(raw_text, &edits);
    debug_assert_eq!(text, candidate);
    Some(DraftRewrite {
        rule: Some(RewriteRule::AttachRelationLabel),
        edits,
        text,
        cursor: Some(candidate_cursor),
        summary: Some(format!("Attached {} to {token_text}", token.text)),
        notices: Vec::new(),
        alias: None,
    })
}

/// A glued `~` or `=` after a complete relation token flips its direction.
/// The scan runs with the trigger removed, then Bob's completion grammar must
/// agree that the caret is in that relation target or label field. This keeps
/// syntax decisions out of weaker token lexing and leaves pasted text literal.
fn toggle_relation_direction(
    raw_text: &str,
    cursor: usize,
) -> Option<DraftRewrite> {
    let trigger_start = cursor.checked_sub(1)?;
    let trigger = *raw_text.as_bytes().get(trigger_start)?;
    if !matches!(trigger, b'~' | b'=')
        || cursor > raw_text.len()
        || !raw_text.is_char_boundary(trigger_start)
        || !raw_text.is_char_boundary(cursor)
    {
        return None;
    }

    let mut stripped = raw_text.to_string();
    stripped.replace_range(trigger_start..cursor, "");
    let line_start = stripped[..trigger_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = stripped[trigger_start..]
        .find('\n')
        .map_or(stripped.len(), |offset| trigger_start + offset);
    let line = stripped.get(line_start..line_end)?;
    let relation = super::relations::scan_line_relations(line, line_start)
        .into_iter()
        .find_map(|scanned| match scanned {
            super::relations::ScannedRelation::Complete(relation)
                if relation.end == trigger_start =>
            {
                Some(relation)
            }
            _ => None,
        })?;

    // `=` is valid relation-label text. Only `~` is an unambiguous flip
    // after a label.
    if trigger == b'=' && relation.label.is_some() {
        return None;
    }

    let field =
        super::completion::completion_field_at(&stripped, trigger_start)?;
    let eligible = if let Some((separator, _)) = relation.separator {
        relation.label.is_some()
            && field.context
                == super::completion::CompletionContext::RelationLabel
            && field.replacement == (separator, relation.end)
    } else {
        let context = match relation.direction {
            RelationDirection::To => {
                super::completion::CompletionContext::RelationTo
            }
            RelationDirection::From => {
                super::completion::CompletionContext::RelationFrom
            }
        };
        relation.label.is_none()
            && field.context == context
            && field.replacement == (relation.start, relation.end)
    };
    if !eligible {
        return None;
    }

    let (edits, new_cursor, new_direction) = match relation.direction {
        RelationDirection::To => (
            vec![
                TextEdit {
                    start: relation.start + 1,
                    end: relation.start + 1,
                    replacement: "~".to_string(),
                },
                TextEdit {
                    start: trigger_start,
                    end: cursor,
                    replacement: String::new(),
                },
            ],
            relation.end + 1,
            RelationDirection::From,
        ),
        RelationDirection::From => (
            vec![
                TextEdit {
                    start: relation.start + 1,
                    end: relation.start + 2,
                    replacement: String::new(),
                },
                TextEdit {
                    start: trigger_start,
                    end: cursor,
                    replacement: String::new(),
                },
            ],
            relation.end - 1,
            RelationDirection::To,
        ),
    };
    let text = apply_text_edits(raw_text, &edits);
    let result_line_start =
        text[..new_cursor].rfind('\n').map_or(0, |index| index + 1);
    let result_line_end = text[new_cursor..]
        .find('\n')
        .map_or(text.len(), |offset| new_cursor + offset);
    let result_line = text.get(result_line_start..result_line_end)?;
    let validated =
        super::relations::scan_line_relations(result_line, result_line_start)
            .into_iter()
            .find_map(|scanned| match scanned {
                super::relations::ScannedRelation::Complete(candidate)
                    if candidate.start == relation.start
                        && candidate.end == new_cursor =>
                {
                    Some(candidate)
                }
                _ => None,
            })?;
    if validated.direction != new_direction
        || validated.note != relation.note
        || validated.block_id != relation.block_id
        || validated.label != relation.label
        || validated.hidden != relation.hidden
    {
        return None;
    }

    let summary = match new_direction {
        RelationDirection::To => "Flipped to Links To",
        RelationDirection::From => "Flipped to Linked From",
    };
    Some(DraftRewrite {
        rule: Some(RewriteRule::ToggleRelationDirection),
        edits,
        text,
        cursor: Some(new_cursor),
        summary: Some(summary.to_string()),
        notices: Vec::new(),
        alias: None,
    })
}

/// A complete plain `@route:id`, `@route^id`, or `@route+id` token —
/// or its sealed project-note form with one trailing `@` (`@route^id@`,
/// `@route:id@`): one `@`, exactly one separator, a valid route, a valid
/// block ID, and no suffix family. The returned flag reports the seal.
fn plain_block_id_parts(token: &str) -> Option<(char, &str, &str, bool)> {
    let rest = token.strip_prefix('@')?;
    if token.starts_with("@@") || token.starts_with("@!") {
        return None;
    }
    if rest.contains('#') || rest.contains('=') || rest.contains('!') {
        return None;
    }
    let mut separators = rest.match_indices([':', '^', '+']);
    let (index, separator_text) = separators.next()?;
    if separators.next().is_some() {
        return None;
    }
    let separator = separator_text.chars().next()?;
    let route = &rest[..index];
    let raw_id = &rest[index + separator_text.len()..];
    // One trailing `@` is the project-note seal; anything else holding
    // `@` is not a plain marker.
    let (id, sealed) = match raw_id.strip_suffix('@') {
        Some(core) => (core, true),
        None if raw_id.contains('@') => return None,
        None => (raw_id, false),
    };
    (is_route_token(route) && is_block_id(id))
        .then_some((separator, route, id, sealed))
}

fn candidate_selects_plain_marker(
    candidate: &str,
    start: usize,
    end: usize,
    stripped: &str,
    separator: char,
    sealed: bool,
    trigger: char,
    route_part: &str,
    id_part: &str,
) -> bool {
    let Some((_, route, block_id, _)) = plain_block_id_parts(stripped) else {
        return false;
    };
    let draft = split_capture_draft(candidate);
    for item in &draft.items {
        for (position, line) in item.lines.iter().enumerate() {
            if !(line.raw.start <= start && end <= line.raw.end) {
                continue;
            }
            let leading = position == 0;
            let (line_text, line_base, line_end) = if leading {
                (line.raw.text, line.raw.start, line.raw.end)
            } else {
                // Deeper lines toggle only where the parsers admit them:
                // beneath a requirement chain, exactly like level 2.
                match super::req_bullets::admitted_authored_lines(item)
                    [position]
                {
                    Some(admitted) => (
                        admitted.authored.body,
                        admitted.authored.body_start,
                        line.raw.end,
                    ),
                    None => return false,
                }
            };
            if start < line_base || end > line_end {
                return false;
            }
            if item.list.is_some() {
                if sealed || !matches!(separator, ':' | '^') {
                    return false;
                }
                let parsed = parse_editor_item(item).item;
                if !parsed.diagnostics.is_empty() {
                    return false;
                }
                let expected_mode = if separator == ':' {
                    EditorMode::PomodoroTask
                } else {
                    EditorMode::Task
                };
                return parsed.mode == expected_mode
                    && parsed.block_id.as_deref() == Some(block_id)
                    && parsed.route.as_deref() == Some(route)
                    && parsed.section.is_none();
            }
            let parsed = (position > 0).then(|| parse_editor_item(item).item);
            if let Some(parsed) = parsed.as_ref().filter(|parsed| {
                matches!(
                    parsed.mode,
                    EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
                )
            }) {
                if sealed
                    || !matches!(separator, ':' | '^')
                    || !parsed.diagnostics.is_empty()
                {
                    return false;
                }
                let id_range = (start + 1, end);
                let project_task = matches!(
                    parsed.mode,
                    EditorMode::ProjectNote | EditorMode::PomodoroProjectNote
                ) && parsed.spans.iter().any(|span| {
                    span.kind == SpanKind::ProjectTaskBlockId
                        && (span.start, span.end) == id_range
                });
                let link = parsed.spans.iter().any(|span| {
                    span.kind == SpanKind::ProjectTaskLinkMarker
                        && span.start == start
                });
                return project_task && link == (separator == ':');
            }
            // A token that, once switched, becomes a member of a target run
            // is eligible, even though the stripped form is not the line's
            // single selected marker. Build the switched draft (same byte
            // length: one separator char replaces another) and ask the
            // editor's run probe whether the switched token joins a run.
            {
                let switched_marker = if sealed {
                    format!("@{route_part}{trigger}{id_part}@")
                } else {
                    format!("@{route_part}{trigger}{id_part}")
                };
                let mut switched = String::with_capacity(candidate.len());
                switched.push_str(candidate.get(..start).unwrap_or(""));
                switched.push_str(&switched_marker);
                switched.push_str(candidate.get(end..).unwrap_or(""));
                let switched_end = start + switched_marker.len();
                let switched_draft = split_capture_draft(&switched);
                for switched_item in &switched_draft.items {
                    let contains = switched_item.lines.iter().any(|line| {
                        line.raw.start <= start && switched_end <= line.raw.end
                    });
                    if !contains {
                        continue;
                    }
                    let (run, _) =
                        super::item::find_editor_target_run(switched_item);
                    if let Some(run) = run
                        && run.selection.members.iter().any(|member| {
                            member.start == start && member.end == switched_end
                        })
                    {
                        return true;
                    }
                }
            }
            // Type markers and `%` directives are transparent to the
            // toggle: mask them so a neighboring `#<type>` or `%s`/`%p`/`%z`
            // never blocks an otherwise plain marker. Masking preserves
            // byte lengths, so every span still indexes the original draft.
            let type_masked = super::type_marker::masked_line(&RawLine {
                text: line_text,
                start: line_base,
                end: line_end,
            });
            let masked = super::directive::masked_line(&RawLine {
                text: &type_masked,
                start: line_base,
                end: line_end,
            });
            let raw_line = RawLine {
                text: &masked,
                start: line_base,
                end: line_end,
            };
            let tokens = tokenize_line_with_spans(&raw_line);
            let parse =
                parse_editor_line(tokens, line_text, line_base, leading, false);
            let Some(marker) = parse.marker.as_ref() else {
                return false;
            };
            if parse.marker_text.as_deref() != Some(stripped) {
                return false;
            }
            let mode_matches = match (separator, sealed) {
                ('^', false) => marker.mode == EditorMode::Task,
                (':', false) => marker.mode == EditorMode::PomodoroTask,
                // A sealed candidate selects the matching project-note
                // mode with no needs.
                ('^', true) => marker.mode == EditorMode::ProjectNote,
                (':', true) => marker.mode == EditorMode::PomodoroProjectNote,
                ('+', false) => matches!(
                    marker.mode,
                    EditorMode::SubBullet | EditorMode::TaskToggle
                ),
                _ => false,
            };
            if !mode_matches
                || !marker.needs.is_empty()
                || marker.section.is_some()
                || marker.pomodoro_start.is_some()
                || marker.pomodoro_close.is_some()
                || marker.route.is_none()
                || marker.block_id.is_none()
            {
                return false;
            }
            let Some(first) = marker.spans.first() else {
                return false;
            };
            let Some(last) = marker.spans.last() else {
                return false;
            };
            return first.start == start && last.end == end;
        }
    }
    false
}

pub(super) fn unchanged_rewrite(
    raw_text: &str,
    cursor: Option<usize>,
    notices: Vec<String>,
) -> DraftRewrite {
    DraftRewrite {
        rule: None,
        edits: Vec::new(),
        text: raw_text.to_string(),
        cursor,
        summary: None,
        notices,
        alias: None,
    }
}

/// One `@@...` declaration token found anywhere in the draft, tagged with
/// the item it sits inside when it is not on a declaration-only line.
pub(super) struct DeclarationOccurrence<'a> {
    pub(super) token: Token<'a>,
    pub(super) owner_item: Option<usize>,
}

/// Select the bare `@@` Rule A1 absorbs into: the one containing or ending
/// at `cursor` when a cursor is given, otherwise the last one in source
/// order. Returns an index into `occurrences`.
pub(super) fn select_bare_declaration(
    occurrences: &[DeclarationOccurrence<'_>],
    cursor: Option<usize>,
) -> Option<usize> {
    let bare_indices = occurrences
        .iter()
        .enumerate()
        .filter(|(_, occurrence)| occurrence.token.text == "@@")
        .map(|(index, _)| index);

    match cursor {
        Some(position) => bare_indices.into_iter().find(|&index| {
            let token = occurrences[index].token;
            position >= token.start && position <= token.end
        }),
        None => bare_indices.into_iter().next_back(),
    }
}

/// The destination-shaped token after a standalone `>` on one parent
/// line, for notices on lines the transfer scan refuses (a trailing `@@`
/// is `transfer_extra_text`, so the scan carries no destination span).
/// Returns `None` when the arrow is glued, escaped, or missing.
fn transfer_destination_token_text<'a>(
    parent: &'a RawLine<'a>,
) -> Option<&'a str> {
    let mut tokens = tokenize_with_spans(parent.text).into_iter();
    loop {
        let token = tokens.next()?;
        if token.text == ">" {
            let next = tokens.next()?;
            return next.text.starts_with('@').then_some(next.text);
        }
    }
}

/// Refuse a bare `@@` typed on a `>` transfer's own line: the transfer
/// destination cannot become a declaration payload. Transfer items surface
/// no declarations, so the normal selection cannot claim these tokens;
/// this mirrors its claiming rule instead — the `@@` containing the
/// cursor, else the last bare `@@` in the draft — and reports the same
/// copy as every other non-absorbable marker.
fn transfer_bare_at_at_notice(
    draft: &CaptureDraft<'_>,
    item_outcomes: &[EditorItemOutcome<'_>],
    occurrences: &[DeclarationOccurrence<'_>],
    raw_text: &str,
    cursor: Option<usize>,
) -> Option<DraftRewrite> {
    use super::transfer::{scan_transfer_line, TransferScan};
    let mut bare: Vec<(usize, usize, usize)> = Vec::new();
    for (item_index, item) in draft.items.iter().enumerate() {
        let Some(parent) = item.lines.first() else {
            continue;
        };
        // Any claimed scan owns the line: a complete transfer, a partial
        // right-hand side, or a teaching error (a trailing `@@` is
        // `transfer_extra_text`). Escaped and unclaimed lines keep the
        // ordinary declaration paths. A claimed merge-in also owns its
        // line, so `@@` there never becomes a declaration payload.
        let transfer_claimed = matches!(
            scan_transfer_line(&parent.raw, item.source, item.lines.len() > 1),
            TransferScan::Valid { .. }
                | TransferScan::Incomplete { .. }
                | TransferScan::Invalid { .. }
        );
        let merge_claimed = !matches!(
            super::merge_in::scan_merge_in_line(
                &parent.raw,
                item.source,
                item.lines.len() > 1,
            ),
            super::merge_in::MergeInScan::Unclaimed
                | super::merge_in::MergeInScan::Escaped { .. }
        );
        if !(transfer_claimed || merge_claimed) {
            continue;
        }
        for token in tokenize_with_spans(parent.raw.text) {
            if token.text == "@@" {
                bare.push((
                    item_index,
                    parent.raw.start + token.start,
                    parent.raw.start + token.end,
                ));
            }
        }
    }
    let (item_index, _, _) = match cursor {
        Some(position) => bare
            .iter()
            .find(|(_, start, end)| *start <= position && position <= *end)
            .copied()?,
        None => {
            let last = bare.last().copied()?;
            let last_occurrence = occurrences
                .iter()
                .filter(|occurrence| occurrence.token.text == "@@")
                .map(|occurrence| occurrence.token.start)
                .next_back();
            if last_occurrence.is_some_and(|start| start > last.1) {
                return None;
            }
            last
        }
    };
    let marker = item_outcomes[item_index]
        .item
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::TransferDestination)
        .and_then(|span| raw_text.get(span.start..span.end))
        .or_else(|| {
            transfer_destination_token_text(
                &draft.items[item_index].lines.first()?.raw,
            )
        })
        .unwrap_or("the transfer destination");
    Some(unchanged_rewrite(
        raw_text,
        cursor,
        vec![format!(
            "@@ cannot take a capture transfer: leave {marker} on this item, or delete it"
        )],
    ))
}

pub(super) enum LocalMarkerAbsorbability {
    Absorbable(String),
    NonAbsorbable,
}

/// Only a plain task route can become a shared `@@` declaration. Markers that
/// select an existing task, section, Pomodoro, or project note stay local.
pub(super) fn classify_local_marker(
    marker: &LocalDestinationMarker,
) -> LocalMarkerAbsorbability {
    match marker.mode {
        EditorMode::Task if marker.block_id.is_none() => {
            LocalMarkerAbsorbability::Absorbable(
                marker.route.clone().unwrap_or_default(),
            )
        }
        EditorMode::RecordNote
        | EditorMode::RecordUpdate
        | EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate
        | EditorMode::Task
        | EditorMode::SubBullet
        | EditorMode::Bullet
        | EditorMode::PomodoroTask
        | EditorMode::PomodoroNote
        | EditorMode::ProjectNote
        | EditorMode::PomodoroProjectNote
        | EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        | EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge
        | EditorMode::PomodoroLink
        | EditorMode::PomodoroClose
        | EditorMode::PomodoroPast
        | EditorMode::PomodoroStart
        | EditorMode::TaskDependency
        | EditorMode::TaskComplete
        | EditorMode::TaskMove
        | EditorMode::TaskMerge
        | EditorMode::Ref
        | EditorMode::NotePull
        | EditorMode::TaskGoto
        | EditorMode::TaskToggle
        | EditorMode::TaskTag
        | EditorMode::TaskSaseBlock => LocalMarkerAbsorbability::NonAbsorbable,
        EditorMode::Incomplete => {
            unreachable!("complete_local_destination_marker filters these out")
        }
    }
}

/// Rule A5: explain why `@@` cannot take this item's single local marker.
pub(super) fn non_absorbable_marker_notice(
    marker: &LocalDestinationMarker,
    item: &EditorItemParse,
) -> String {
    let route = marker.route.as_deref().unwrap_or("route");
    match marker.mode {
        EditorMode::SubBullet => format!(
            "@@ cannot take an existing task destination: leave {} on this item, or delete it and declare @@{route}",
            marker.text
        ),
        EditorMode::Bullet => format!(
            "@@ cannot take a section: leave {} on this item, or delete it and declare @@{route}",
            marker.text
        ),
        EditorMode::Task => format!(
            "@@ cannot take a block ID: leave {} on this item, or delete it and declare @@{route}",
            marker.text
        ),
        EditorMode::PomodoroTask => format!(
            "@@ cannot take a Pomodoro link: leave {} on this item, or delete it and declare @@{route}",
            marker.text
        ),
        EditorMode::PomodoroNote => format!(
            "@@ cannot take a Pomodoro note: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => format!(
            "@@ cannot take a project note: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::RecordNote => format!(
            "@@ cannot take a record note: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::RecordUpdate => format!(
            "@@ cannot take a record update: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::TaskToggle => format!(
            "@@ cannot take an existing task destination: leave {} on this item, or delete it and declare @@{route}",
            marker.text,
        ),
        EditorMode::TaskTag => format!(
            "@@ cannot take an existing task tag edit: leave {} on this item, or delete it and declare @@{route}",
            marker.text,
        ),
        EditorMode::TaskSaseBlock => format!(
            "@@ cannot take an existing task SASE block edit: leave {} on this item, or delete it and declare @@{route}",
            marker.text,
        ),
        EditorMode::PomodoroAdjust => format!(
            "@@ cannot take a Pomodoro adjustment: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroShift => format!(
            "@@ cannot take a Pomodoro shift: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroSplit => format!(
            "@@ cannot take a Pomodoro split: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroMerge => format!(
            "@@ cannot take a Pomodoro merge: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroLink => format!(
            "@@ cannot take a Pomodoro link: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroClose => format!(
            "@@ cannot take a Pomodoro close: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroStart => format!(
            "@@ cannot take a Pomodoro start: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::PomodoroPast => format!(
            "@@ cannot take a past Pomodoro: leave {} on this item, or delete it",
            marker.text
        ),
        // A dependency-only marker names an existing task: absorbing it
        // into `@@` would change which task the prerequisites attach to.
        EditorMode::TaskDependency => format!(
            "@@ cannot take a task relationship owner ({}): leave {} on this item, or delete it",
            {
                let mut candidates: Vec<(usize, &str)> = Vec::new();
                candidates.extend(
                    item.dependencies
                        .first()
                        .map(|entry| (entry.start, "&")),
                );
                candidates.extend(
                    item.blocked_tasks
                        .first()
                        .map(|entry| (entry.start, "*")),
                );
                candidates.extend(
                    item.relations.first().map(|entry| (entry.start, "~")),
                );
                candidates.sort_by_key(|(start, _)| *start);
                candidates
                    .first()
                    .map(|(_, sigil)| *sigil)
                    .unwrap_or("&")
            },
            marker.text,
        ),
        // A completion token names an existing task: absorbing it into
        // `@@` would change which task gets completed.
        EditorMode::TaskComplete => format!(
            "@@ cannot take a task completion: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::TaskMove | EditorMode::TaskMerge => format!(
            "@@ cannot take a capture transfer: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::Ref => format!(
            "@@ cannot take a reference link: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::NotePull => format!(
            "@@ cannot take a note pull: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::TaskGoto => format!(
            "@@ cannot take a Go To address: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate => format!(
            "@@ cannot take a notebook destination: leave {} on this item, or delete it",
            marker.text
        ),
        EditorMode::Incomplete => {
            unreachable!("complete_local_destination_marker filters these out")
        }
    }
}

pub(super) fn absorb_local_marker_summary(
    marker_text: &str,
    payload: &str,
) -> String {
    format!("Moved {marker_text} into @@{payload}")
}

pub(super) fn absorb_declaration_summary(payload: &str) -> String {
    format!("Moved the @@{payload} declaration here")
}

/// Build every edit Rule A1's absorption needs: the bare `@@` becomes
/// `@@<payload>`, every other declaration token in the draft is deleted, and
/// -- for `AbsorbLocalMarker` only -- `extra_deletion` (the local marker's
/// own span, which is not itself a declaration token) is deleted too.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish_absorption(
    raw_text: &str,
    cursor: Option<usize>,
    draft: &CaptureDraft<'_>,
    occurrences: &[DeclarationOccurrence<'_>],
    selected_index: usize,
    rule: RewriteRule,
    payload: &str,
    extra_deletion: Option<(usize, usize)>,
    summary: String,
) -> DraftRewrite {
    let selected_token = occurrences[selected_index].token;
    let replacement = format!("@@{payload}");

    let mut edits = vec![TextEdit {
        start: selected_token.start,
        end: selected_token.end,
        replacement: replacement.clone(),
    }];

    for (index, occurrence) in occurrences.iter().enumerate() {
        if index == selected_index {
            continue;
        }
        edits.extend(deletion_edits_for_token(
            raw_text,
            draft,
            (occurrence.token.start, occurrence.token.end),
        ));
    }
    if let Some(span) = extra_deletion {
        edits.extend(deletion_edits_for_token(raw_text, draft, span));
    }

    edits.sort_by_key(|edit| edit.start);
    debug_assert!(
        edits.windows(2).all(|pair| pair[0].end <= pair[1].start),
        "rewrite_draft edits must not overlap: {edits:?}"
    );

    let text = apply_text_edits(raw_text, &edits);
    let cursor = cursor.map(|_| {
        mapped_cursor_after(&edits, selected_token.start, replacement.len())
    });

    DraftRewrite {
        rule: Some(rule),
        edits,
        text,
        cursor,
        summary: Some(summary),
        notices: Vec::new(),
        alias: None,
    }
}

pub(crate) fn apply_text_edits(raw_text: &str, edits: &[TextEdit]) -> String {
    let mut result = String::with_capacity(raw_text.len());
    let mut cursor = 0usize;
    for edit in edits {
        result.push_str(&raw_text[cursor..edit.start]);
        result.push_str(&edit.replacement);
        cursor = edit.end;
    }
    result.push_str(&raw_text[cursor..]);
    result
}

/// Map `replace_start` (the position of the replaced bare `@@` in the
/// original text) through every edit that lands before it, then add
/// `replacement_len` so the result sits just past the rewritten
/// `@@<payload>` token, per Rule A1's cursor contract.
pub(super) fn mapped_cursor_after(
    edits: &[TextEdit],
    replace_start: usize,
    replacement_len: usize,
) -> usize {
    let mut delta: i64 = 0;
    for edit in edits {
        if edit.end <= replace_start {
            delta +=
                edit.replacement.len() as i64 - (edit.end - edit.start) as i64;
        }
    }
    (replace_start as i64 + delta) as usize + replacement_len
}

/// One physical line's byte bounds, plus the `[content_start, content_end)`
/// sub-range `deletion_edits_for_token` tokenizes: the whole line for a
/// parent or declaration-only line, or the authored body after its bullet
/// marker for a child line.
pub(super) struct DeletionLineContext<'a> {
    pub(super) physical: RawLine<'a>,
    pub(super) content_start: usize,
    pub(super) content_end: usize,
}

pub(super) fn deletion_line_context<'a>(
    raw_text: &'a str,
    draft: &CaptureDraft<'a>,
    target: (usize, usize),
) -> DeletionLineContext<'a> {
    let physical = *split_physical_lines(raw_text)
        .iter()
        .find(|line| line.start <= target.0 && target.1 <= line.end)
        .expect("deleted token must sit on some physical line");

    let is_declaration_only_line =
        draft.declarations.iter().any(|declaration| {
            (declaration.token.start, declaration.token.end) == target
        });
    if is_declaration_only_line {
        return DeletionLineContext {
            physical,
            content_start: physical.start,
            content_end: physical.end,
        };
    }

    for item in &draft.items {
        let Some((position, item_line)) =
            item.lines.iter().enumerate().find(|(_, line)| {
                line.raw.start <= target.0 && target.1 <= line.raw.end
            })
        else {
            continue;
        };
        if position == 0 {
            return DeletionLineContext {
                physical,
                content_start: physical.start,
                content_end: physical.end,
            };
        }
        return match classify_authored_line_capped(item_line.raw, TWO_LEVEL_CAP)
        {
            AuthoredLineClass::Item(authored) => DeletionLineContext {
                physical,
                content_start: authored.body_start,
                content_end: item_line.raw.end,
            },
            _ => DeletionLineContext {
                physical,
                content_start: physical.start,
                content_end: physical.end,
            },
        };
    }

    DeletionLineContext {
        physical,
        content_start: physical.start,
        content_end: physical.end,
    }
}

/// Delete one token per the whitespace rule: the whole physical line
/// (terminator included) when it is the only token in its content region,
/// otherwise the token plus whichever adjacent whitespace run keeps no
/// double space behind -- the preceding run when the token ends its content
/// region, otherwise the following run.
pub(super) fn deletion_edits_for_token(
    raw_text: &str,
    draft: &CaptureDraft<'_>,
    target: (usize, usize),
) -> Vec<TextEdit> {
    let context = deletion_line_context(raw_text, draft, target);
    let region_text = &raw_text[context.content_start..context.content_end];
    let tokens: Vec<Token<'_>> = tokenize_with_spans(region_text)
        .into_iter()
        .map(|token| Token {
            text: token.text,
            start: token.start + context.content_start,
            end: token.end + context.content_start,
        })
        .collect();
    let index = tokens
        .iter()
        .position(|token| (token.start, token.end) == target)
        .expect("deleted token must appear in its own content region");

    if tokens.len() == 1 {
        let (start, end) = whole_line_deletion_span(raw_text, context.physical);
        return vec![TextEdit {
            start,
            end,
            replacement: String::new(),
        }];
    }

    let (start, end) = if index == tokens.len() - 1 {
        (tokens[index - 1].end, target.1)
    } else {
        (target.0, tokens[index + 1].start)
    };
    vec![TextEdit {
        start,
        end,
        replacement: String::new(),
    }]
}

/// The span of `line` plus its own trailing line terminator (zero-length
/// when `line` is the draft's last physical line). Always claiming the
/// *trailing* terminator, never the preceding one, keeps adjacent whole-line
/// deletions from fighting over the same terminator bytes.
pub(super) fn whole_line_deletion_span(
    raw_text: &str,
    line: RawLine<'_>,
) -> (usize, usize) {
    let bytes = raw_text.as_bytes();
    let terminator_len = match bytes.get(line.end) {
        Some(b'\r') => {
            if bytes.get(line.end + 1) == Some(&b'\n') {
                2
            } else {
                1
            }
        }
        Some(b'\n') => 1,
        _ => 0,
    };
    (line.start, line.end + terminator_len)
}
