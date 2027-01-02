//! Draft splitting, authored-line classification, and global declarations.

use super::editor_model::{EditorMode, SpanKind};
use super::editor_parse::*;
use super::item::*;
use super::line::*;
use super::markers::*;
use super::model::*;
use crate::native::url_routing::is_url_list_line;

/// Split `raw` into physical lines on LF, CRLF, and bare CR alike, so pasted
/// Windows and classic-Mac text behaves exactly like LF text. Byte offsets
/// index the original, un-normalized `raw` string. A trailing line
/// terminator does not produce an extra empty final line; an empty `raw`
/// produces zero lines.
pub(crate) fn split_physical_lines(raw: &str) -> Vec<RawLine<'_>> {
    let bytes = raw.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;

    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push(RawLine {
                    text: &raw[start..index],
                    start,
                    end: index,
                });
                index += 1;
                start = index;
            }
            b'\r' => {
                lines.push(RawLine {
                    text: &raw[start..index],
                    start,
                    end: index,
                });
                index += 1;
                if bytes.get(index) == Some(&b'\n') {
                    index += 1;
                }
                start = index;
            }
            _ => index += 1,
        }
    }

    if start < raw.len() {
        lines.push(RawLine {
            text: &raw[start..],
            start,
            end: raw.len(),
        });
    }

    lines
}

/// Split a draft into declaration-only `@@` lines and the real capture
/// items. A declaration-only line is removed before blank-line item
/// splitting, so it neither becomes an item nor separates adjacent body
/// lines. Item ranges and line numbers always refer back to the complete
/// original draft. A parent line holding a whitespace-separated
/// session-operator chain (`+2 x`) is split into one single-token item per
/// operator; see [`session_chain_tokens`].
#[derive(Debug, Clone)]
enum DraftElement<'a> {
    Line(ItemLine<'a>),
    Fence(super::sase_block::RawSaseFence),
    RecipeLine(super::sase_block::RawSaseRecipeLine),
}

pub(crate) fn split_capture_draft(raw: &str) -> CaptureDraft<'_> {
    split_capture_draft_inner(raw, true, true)
}

/// Split a draft without recognizing capture lists: headers stay ordinary
/// lines. Used for template rows and forced-destination parses, where
/// `@tokens` keep their literal meaning.
pub(crate) fn split_capture_draft_no_lists(raw: &str) -> CaptureDraft<'_> {
    split_capture_draft_inner(raw, false, false)
}

/// Split a draft with isolated SASE child-fence extraction active.
pub(crate) fn split_capture_draft_with_sase_blocks(
    raw: &str,
    allow_lists: bool,
) -> CaptureDraft<'_> {
    split_capture_draft_inner(raw, allow_lists, true)
}

fn split_capture_draft_inner(
    raw: &str,
    allow_lists: bool,
    sase_blocks: bool,
) -> CaptureDraft<'_> {
    let lines = split_physical_lines(raw);
    let fences = if sase_blocks {
        super::sase_block::scan_child_fences(raw, &lines)
    } else {
        Vec::new()
    };
    let recipe_lines = if sase_blocks {
        super::sase_block::scan_recipe_lines(raw, &lines, &fences)
    } else {
        Vec::new()
    };
    let mut declarations = Vec::new();
    let mut elements = Vec::with_capacity(lines.len());
    let mut index = 0usize;
    let mut fence_cursor = 0usize;
    let mut recipe_cursor = 0usize;

    while index < lines.len() {
        if let Some(fence) = fences.get(fence_cursor)
            && fence.open_line_index == index
        {
            elements.push(DraftElement::Fence(fence.clone()));
            index = fence.end_line_index + 1;
            fence_cursor += 1;
            continue;
        }
        if let Some(recipe) = recipe_lines.get(recipe_cursor)
            && recipe.line_index == index
        {
            elements.push(DraftElement::RecipeLine(recipe.clone()));
            index += 1;
            recipe_cursor += 1;
            continue;
        }
        let line = lines[index];
        let tokens = tokenize_line_with_spans(&line);
        if !tokens.is_empty()
            && tokens.iter().all(|token| token.text.starts_with("@@"))
        {
            declarations.extend(tokens.into_iter().map(|token| {
                GlobalDeclarationToken {
                    token,
                    line_number: index + 1,
                }
            }));
            index += 1;
            continue;
        }

        elements.push(DraftElement::Line(ItemLine {
            raw: line,
            line_number: index + 1,
        }));
        index += 1;
    }

    CaptureDraft {
        declarations,
        items: split_items_from_elements(
            &elements,
            raw,
            allow_lists,
            sase_blocks,
        ),
    }
}

/// A configured route-scope token in an ordinary local route slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteScopeToken<'a> {
    pub(crate) token: &'a str,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) key: char,
    pub(crate) kind: RouteScopeKind,
}

/// Find configured scope tokens only at the first or last token of an
/// item's parent line. Quoted, escaped, glued, global, and suffixed forms
/// therefore retain their existing grammar.
pub(crate) fn route_scope_tokens_for_item_with_sase<'a>(
    item: &CaptureItem<'a>,
    scopes: &std::collections::BTreeMap<char, RouteScopeKind>,
    sase_blocks: bool,
) -> Vec<RouteScopeToken<'a>> {
    if scopes.is_empty() {
        return Vec::new();
    }

    let Some(mut parent) = item.lines.first().map(|line| line.raw) else {
        return Vec::new();
    };
    if sase_blocks
        && let Some(tail) =
            super::directive::scan_sase_tail_in_line(parent.text, parent.start)
    {
        let prefix_len = tail.delimiter_start - parent.start;
        parent = RawLine {
            text: &parent.text[..prefix_len],
            start: parent.start,
            end: tail.delimiter_start,
        };
    }
    // Most capture drafts have no route marker. Avoid tokenizing them and,
    // more importantly, avoid reparsing their item just to prove there is no
    // configured scope token.
    if !parent.text.as_bytes().contains(&b'@') {
        return Vec::new();
    }
    let tokens = tokenize_with_spans(parent.text);
    let Some(first) = tokens.first() else {
        return Vec::new();
    };
    let last = tokens.last().expect("non-empty token list");
    let mut result = Vec::new();
    for token in [Some(first), Some(last)].into_iter().flatten() {
        if result.iter().any(|found: &RouteScopeToken<'_>| {
            found.start == parent.start + token.start
        }) {
            continue;
        }
        let Some(route) = token.text.strip_prefix('@') else {
            continue;
        };
        if route.starts_with('@') {
            continue;
        }
        let mut chars = route.chars();
        let Some(key) = chars.next().filter(|key| matches!(key, '1'..='9'))
        else {
            continue;
        };
        let rest = chars.as_str();
        if rest.chars().next().is_some_and(|ch| ch.is_ascii_digit())
            || !is_route_token(route)
        {
            continue;
        }
        let Some(kind) = scopes.get(&key).copied() else {
            continue;
        };
        let start = parent.start + token.start;
        let end = parent.start + token.end;
        result.push(RouteScopeToken {
            token: token.text,
            start,
            end,
            key,
            kind,
        });
    }

    if result.is_empty() {
        return result;
    }

    // Restrict scopes to slots the existing grammar already resolves as a
    // local route. Do this only after a configured scope-shaped token is
    // present, so ordinary text keeps the pre-scope parse cost.
    let ordinary = super::editor_parse::parse_editor_item_top_inner(
        item,
        &EditorParseOptions::routing_off(),
    );
    if !matches!(
        ordinary.item.mode,
        EditorMode::Task
            | EditorMode::Bullet
            | EditorMode::Incomplete
            | EditorMode::NotePull
    ) {
        return Vec::new();
    }
    result.retain(|scope| {
        ordinary.item.spans.iter().any(|span| {
            span.kind == SpanKind::Route
                && span.start == scope.start
                && span.end == scope.end
        })
    });
    result
}

/// Split blank-line-separated item lines into [`CaptureItem`]s. A parent
/// line that is a session-operator chain yields one single-token item per
/// operator; see [`push_capture_item`]. When `allow_lists` is set, a
/// column-zero list header also starts a new item even with no blank line
/// before it, and a header-led block splits into one item per bullet.
pub(super) fn split_items_from_item_lines<'a>(
    lines: &[ItemLine<'a>],
    source: &'a str,
    allow_lists: bool,
) -> Vec<CaptureItem<'a>> {
    let elements = lines
        .iter()
        .copied()
        .map(DraftElement::Line)
        .collect::<Vec<_>>();
    split_items_from_elements(&elements, source, allow_lists, false)
}

fn split_items_from_elements<'a>(
    elements: &[DraftElement<'a>],
    source: &'a str,
    allow_lists: bool,
    sase_blocks: bool,
) -> Vec<CaptureItem<'a>> {
    let mut items = Vec::new();
    let mut current: Vec<DraftElement<'a>> = Vec::new();

    for element in elements.iter().cloned() {
        match element {
            DraftElement::Fence(fence) => {
                current.push(DraftElement::Fence(fence));
            }
            DraftElement::RecipeLine(recipe) => {
                if current
                    .iter()
                    .any(|elem| matches!(elem, DraftElement::Line(_)))
                {
                    current.push(DraftElement::RecipeLine(recipe));
                } else {
                    current.push(DraftElement::Line(ItemLine {
                        raw: RawLine {
                            text: &source[recipe.line_start..recipe.line_end],
                            start: recipe.line_start,
                            end: recipe.line_end,
                        },
                        line_number: recipe.line_index + 1,
                    }));
                }
            }
            DraftElement::Line(line) => {
                if line.raw.text.trim().is_empty() {
                    push_capture_item_elements(
                        &mut items,
                        &mut current,
                        source,
                        allow_lists,
                        sase_blocks,
                    );
                    continue;
                }
                if allow_lists
                    && !current.is_empty()
                    && detect_list_header(&line.raw).is_some()
                {
                    push_capture_item_elements(
                        &mut items,
                        &mut current,
                        source,
                        allow_lists,
                        sase_blocks,
                    );
                }

                current.push(DraftElement::Line(line));
            }
        }
    }

    push_capture_item_elements(
        &mut items,
        &mut current,
        source,
        allow_lists,
        sase_blocks,
    );
    items
}

/// A lone `@route` / `@route#section` line that heads a capture list.
/// `exact` preserves a quoted selector's exact-match semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListHeader {
    pub(crate) route: String,
    pub(crate) section: Option<String>,
    pub(crate) exact: bool,
    pub(crate) kind: ListKind,
    pub(crate) has_section_hash: bool,
}

/// Parse one complete list-header route token, recognizing a quoted
/// `#` selector that may hold spaces. Returns the route, section, exact
/// flag, and list kind. A multi-token line, an incomplete literal, or
/// trailing bytes after a closing quote are not a complete header.
fn parse_list_header_token(
    trimmed: &str,
) -> Option<(String, Option<String>, bool, ListKind, bool)> {
    use super::pomodoro_literal::expand_literal_token;
    if trimmed.starts_with("@@") || !trimmed.starts_with('@') {
        return None;
    }
    let first = trimmed.split_whitespace().next()?;
    let (marker, len) = expand_literal_token(trimmed, first);
    if len != trimmed.len() {
        return None;
    }
    let Some(hash) = marker.find('#') else {
        let route_part = marker.strip_prefix('@')?;
        if !super::markers::is_route_token(route_part) {
            return None;
        }
        return Some((
            route_part.to_ascii_lowercase(),
            None,
            false,
            ListKind::Tasks,
            false,
        ));
    };
    let route_part = marker[1..hash].to_string();
    if !super::markers::is_route_token(&route_part) {
        return None;
    }
    let after_hash = &marker[hash + 1..];
    if after_hash.is_empty() {
        return Some((
            route_part.to_ascii_lowercase(),
            None,
            false,
            ListKind::Notes,
            true,
        ));
    }
    let parsed = super::tokens::parse_hash_section_and_id(after_hash);
    // `#section^id` is a complete named-bullet marker, never a list header.
    if parsed.has_caret
        || parsed.quoted_incomplete
        || parsed.incomplete_section
        || parsed.incomplete_block_id
    {
        return None;
    }
    if parsed.exact {
        let section = parsed.section?;
        if section.is_empty() {
            return None;
        }
        return Some((
            route_part.to_ascii_lowercase(),
            Some(section),
            true,
            ListKind::Notes,
            true,
        ));
    }
    if after_hash.contains(char::is_whitespace) {
        return None;
    }
    Some((
        route_part.to_ascii_lowercase(),
        parsed.section,
        false,
        ListKind::Notes,
        true,
    ))
}

/// Detect a list header: a column-zero line whose trimmed text is exactly
/// one complete route token (`@route`, `@route#section`,
/// `@route#"Literal"` with spaces, or `@route#`). `@@` declarations,
/// indented lines, and multi-token lines never qualify; anything else
/// keeps its existing meaning. Surrounding whitespace on the header line
/// is honored via trimming, while indented later lines never start lists.
pub(crate) fn detect_list_header(line: &RawLine<'_>) -> Option<ListHeader> {
    if line.text.len() != line.text.trim_start().len() {
        return None;
    }
    let trimmed = line.text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (route, section, exact, kind, has_section_hash) =
        parse_list_header_token(trimmed)?;
    // Only task and bullet markers head lists; operators, links, toggles,
    // and project notes keep their existing meanings.
    match kind {
        ListKind::Tasks | ListKind::Notes => Some(ListHeader {
            route,
            section,
            exact,
            kind,
            has_section_hash,
        }),
    }
}

/// Group a header-led block into its ownerless leading lines plus one
/// per-bullet block (each bullet plus the nested lines that follow it).
/// Placeholders never start a block and never reset the current bullet, and
/// only deep ones are kept; any other non-bullet line joins the current block (or the ownerless prefix
/// when no bullet precedes it) so the item parser reports its existing
/// orphan/nested/continuation diagnostic.
#[derive(Default)]
struct ListBulletGroup<'a> {
    lines: Vec<ItemLine<'a>>,
    fences: Vec<super::sase_block::RawSaseFence>,
    recipe_lines: Vec<super::sase_block::RawSaseRecipeLine>,
}

fn group_list_blocks_elements<'a>(
    elements: &[DraftElement<'a>],
) -> (ListBulletGroup<'a>, Vec<ListBulletGroup<'a>>) {
    let mut ownerless = ListBulletGroup::default();
    let mut bullets: Vec<ListBulletGroup<'a>> = Vec::new();
    let mut current: Option<ListBulletGroup<'a>> = None;
    for element in elements.iter().skip(1).cloned() {
        match element {
            DraftElement::Fence(fence) => {
                if let Some(block) = current.as_mut() {
                    block.fences.push(fence);
                } else {
                    ownerless.fences.push(fence);
                }
            }
            DraftElement::RecipeLine(recipe) => {
                if let Some(block) = current.as_mut() {
                    block.recipe_lines.push(recipe);
                } else {
                    ownerless.recipe_lines.push(recipe);
                }
            }
            DraftElement::Line(line) => {
                match classify_authored_line(line.raw) {
                    // A deep placeholder stays with its bullet, so a
                    // reader that stops at two levels still refuses it.
                    AuthoredLineClass::EmptyOrPlaceholder => {
                        if let Some(block) = current.as_mut()
                            && classify_authored_line_capped(
                                line.raw,
                                TWO_LEVEL_CAP,
                            ) == AuthoredLineClass::Invalid
                        {
                            block.lines.push(line);
                        }
                    }
                    AuthoredLineClass::Item(authored)
                        if authored.depth.is_first() =>
                    {
                        if let Some(block) = current.take() {
                            bullets.push(block);
                        }
                        current = Some(ListBulletGroup {
                            lines: vec![line],
                            fences: Vec::new(),
                            recipe_lines: Vec::new(),
                        });
                    }
                    AuthoredLineClass::Item(_) | AuthoredLineClass::Invalid => {
                        if let Some(block) = current.as_mut() {
                            block.lines.push(line);
                        } else {
                            ownerless.lines.push(line);
                        }
                    }
                }
            }
        }
    }
    if let Some(block) = current.take() {
        bullets.push(block);
    }
    (ownerless, bullets)
}

fn span_bounds(
    lines: &[ItemLine<'_>],
    fences: &[super::sase_block::RawSaseFence],
    recipe_lines: &[super::sase_block::RawSaseRecipeLine],
) -> (usize, usize, usize, usize) {
    let start = lines
        .first()
        .map(|l| l.raw.start)
        .into_iter()
        .chain(fences.first().map(|f| f.block_range.0))
        .chain(recipe_lines.first().map(|r| r.line_start))
        .min()
        .unwrap_or(0);
    let end = lines
        .last()
        .map(|l| l.raw.end)
        .into_iter()
        .chain(fences.last().map(|f| f.block_range.1))
        .chain(recipe_lines.last().map(|r| r.line_end))
        .max()
        .unwrap_or(start);
    let line_start = lines
        .first()
        .map(|l| l.line_number)
        .into_iter()
        .chain(fences.first().map(|f| f.open_line_index + 1))
        .chain(recipe_lines.first().map(|r| r.line_index + 1))
        .min()
        .unwrap_or(1);
    let line_end = lines
        .last()
        .map(|l| l.line_number)
        .into_iter()
        .chain(fences.last().map(|f| f.end_line_index + 1))
        .chain(recipe_lines.last().map(|r| r.line_index + 1))
        .max()
        .unwrap_or(line_start);
    (start, end, line_start, line_end)
}

/// Push one header-led block as one [`CaptureItem`] per nonempty list
/// bullet plus at most one ownerless prefix item. Each per-bullet item holds
/// zero-copy slices of the original draft (the bullet's body slice plus its
/// nested lines) with a shared [`ListContext`], so every span, range, and
/// diagnostic offset stays exact. A header with no bullets and no stray
/// lines becomes one header-only item carrying `count: 0`.
fn push_list_items_elements<'a>(
    items: &mut Vec<CaptureItem<'a>>,
    current: &mut Vec<DraftElement<'a>>,
    source: &'a str,
    header: ListHeader,
) {
    let block_elements = std::mem::take(current);
    let Some(DraftElement::Line(first)) = block_elements.first() else {
        return;
    };
    let (ownerless, bullets) = group_list_blocks_elements(&block_elements);
    let base = ListContext {
        kind: header.kind,
        route: header.route,
        section: header.section,
        header_line: first.line_number,
        position: 0,
        count: bullets.len(),
        exact: header.exact,
        header_start: first.raw.start,
        header_end: first.raw.end,
        ownerless: false,
        has_section_hash: header.has_section_hash,
    };
    let mut emitted_ownerless = false;
    if !ownerless.lines.is_empty()
        || !ownerless.fences.is_empty()
        || !ownerless.recipe_lines.is_empty()
    {
        let (start, end, line_start, line_end) = span_bounds(
            &ownerless.lines,
            &ownerless.fences,
            &ownerless.recipe_lines,
        );
        items.push(CaptureItem {
            source,
            index: items.len(),
            start,
            end,
            line_start,
            line_end,
            lines: ownerless.lines,
            list: Some(ListContext {
                ownerless: true,
                ..base.clone()
            }),
            sase_fences: ownerless.fences,
            sase_recipe_lines: ownerless.recipe_lines,
        });
        emitted_ownerless = true;
    }
    for (position, bullet) in bullets.into_iter().enumerate() {
        let (start, line_start, parent, lines_end, lines_line_end) = {
            let first_bullet = bullet.lines.first().expect("nonempty bullet");
            let last_bullet = bullet.lines.last().expect("nonempty bullet");
            let authored = match classify_authored_line(first_bullet.raw) {
                AuthoredLineClass::Item(authored) => authored,
                _ => continue,
            };
            let parent = ItemLine {
                raw: RawLine {
                    text: authored.body,
                    start: authored.body_start,
                    end: first_bullet.raw.end,
                },
                line_number: first_bullet.line_number,
            };
            (
                first_bullet.raw.start,
                first_bullet.line_number,
                parent,
                last_bullet.raw.end,
                last_bullet.line_number,
            )
        };
        let end = bullet
            .fences
            .last()
            .map_or(lines_end, |f| lines_end.max(f.block_range.1))
            .max(bullet.recipe_lines.last().map_or(lines_end, |r| r.line_end));
        let line_end = bullet
            .fences
            .last()
            .map_or(lines_line_end, |f| {
                lines_line_end.max(f.end_line_index + 1)
            })
            .max(
                bullet
                    .recipe_lines
                    .last()
                    .map_or(lines_line_end, |r| r.line_index + 1),
            );
        let mut lines = Vec::with_capacity(bullet.lines.len());
        lines.push(parent);
        lines.extend(bullet.lines.into_iter().skip(1));
        items.push(CaptureItem {
            source,
            index: items.len(),
            start,
            end,
            line_start,
            line_end,
            lines,
            list: Some(ListContext {
                position: position + 1,
                ..base.clone()
            }),
            sase_fences: bullet.fences,
            sase_recipe_lines: bullet.recipe_lines,
        });
    }
    if base.count == 0 && !emitted_ownerless {
        items.push(CaptureItem {
            source,
            index: items.len(),
            start: first.raw.start,
            end: first.raw.end,
            line_start: first.line_number,
            line_end: first.line_number,
            lines: vec![*first],
            list: Some(base),
            sase_fences: Vec::new(),
            sase_recipe_lines: Vec::new(),
        });
    }
}

/// Merge spaced exact-name past tokens (`x=3#"DEEP WORK"`) that
/// `masked_tokens` split on whitespace. Only `x=` tokens with an
/// unterminated literal in their first whitespace piece expand through the
/// closing quote plus glued `!` and `=X` suffixes (up to the next
/// whitespace), preserving absolute offsets. A retired `@D` after the
/// literal stays claimed with the token so it teaches its rewrite. The
/// following inline entry or next session token is never swallowed.
fn merge_past_literal_tokens<'a>(
    raw: &RawLine<'a>,
    mut tokens: Vec<Token<'a>>,
) -> Vec<Token<'a>> {
    use super::pomodoro_literal::{
        lex_exact_name_after_hash, opens_exact_name,
    };
    let mut index = 0;
    while index < tokens.len() {
        let first = tokens[index].text;
        if !first.starts_with("x=") {
            index += 1;
            continue;
        }
        let Some(hash_rel) = first.find('#') else {
            index += 1;
            continue;
        };
        let after_hash_in_first = &first[hash_rel + 1..];
        if !opens_exact_name(after_hash_in_first) {
            index += 1;
            continue;
        }
        // Already whole when the literal closes inside the first piece.
        if lex_exact_name_after_hash(
            after_hash_in_first,
            after_hash_in_first.len(),
        )
        .is_some_and(|lex| lex.complete)
        {
            index += 1;
            continue;
        }
        let rel_start = tokens[index].start.saturating_sub(raw.start);
        let from = raw.text.get(rel_start..).unwrap_or(first);
        if !from.starts_with(first) {
            index += 1;
            continue;
        }
        let Some(hash_in_from) = from.find('#') else {
            index += 1;
            continue;
        };
        let after_hash_full = &from[hash_in_from + 1..];
        let Some(lex) =
            lex_exact_name_after_hash(after_hash_full, after_hash_full.len())
        else {
            index += 1;
            continue;
        };
        let literal_end = hash_in_from + 1 + lex.literal_len;
        let after_literal = from.get(literal_end..).unwrap_or("");
        let suffix_len = after_literal
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(after_literal.len());
        let expanded_len = literal_end + suffix_len;
        if expanded_len <= first.len() {
            index += 1;
            continue;
        }
        let expanded = from.get(..expanded_len).unwrap_or(first);
        let consumed_end = tokens[index].start + expanded_len;
        let mut end = index + 1;
        while end < tokens.len() && tokens[end].start < consumed_end {
            end += 1;
        }
        tokens[index] = Token {
            text: expanded,
            start: tokens[index].start,
            end: tokens[index].start + expanded_len,
        };
        tokens.drain(index + 1..end);
        index += 1;
    }
    tokens
}

/// Masked whitespace tokens plus merged past literals, the view
/// [`session_chain_tokens`] uses to decide whether a line is a chain.
pub(super) fn line_session_view_tokens<'a>(
    line: &RawLine<'a>,
) -> Vec<Token<'a>> {
    merge_past_literal_tokens(line, super::type_marker::masked_tokens(line))
}

/// Return the line's whitespace-separated tokens when the parent line is
/// a session-operator chain: at least two tokens, every one passing
/// [`is_session_chain_token`]. A single token is never a chain, so the
/// existing single-token path stays byte-identical. Past tokens with spaced
/// exact names stay whole via [`merge_past_literal_tokens`].
pub(super) fn session_chain_tokens<'a>(
    line: &RawLine<'a>,
) -> Option<Vec<Token<'a>>> {
    let tokens = line_session_view_tokens(line);
    if tokens.len() >= 2
        && tokens.iter().enumerate().all(|(index, token)| {
            is_session_chain_token_at(token.text, index, &tokens)
        })
    {
        Some(tokens)
    } else {
        None
    }
}

/// Whether a chain token is a whole-item close: a bare `x`, `x<N>…`,
/// `x#…`, a past `x=` token, or a retired `=x`/`=*`/`=!` spelling that
/// teaches the rewrite. Past counts as a close so it owns inline entries
/// and child bullets.
fn is_chain_close_token(token: &str) -> bool {
    if super::close_selection::is_sized_whole_item_close_shape(token) {
        // Sized closes still own a chain when they sit in front position;
        // the position-aware scan decides membership. Past records stay
        // close-like so they own inline entries and child bullets.
        return true;
    }
    matches!(
        super::item::session_equals_token(token),
        Some(super::item::EqualsToken::Close)
            | Some(super::item::EqualsToken::Past { .. })
    )
}

/// Whether a token starts a new session: a whole-item start (`=`, `=<X>`,
/// `=name`, `=<X>name`, `=<X>#name` when needed, `=~K` with its drop part)
/// or a whole-item close (`x…`).
/// Adjust/shift tokens (`+1`, `-`, `--`) never start a session, so they
/// stay entry text unless a start or close precedes them in the trail.
fn is_trail_head_token(token: &str) -> bool {
    if super::close_selection::is_sized_whole_item_close_shape(token) {
        return false;
    }
    super::item::session_equals_token(token).is_some()
}

/// One inline-close split: the lead (maximal session-token prefix), its
/// last whole-item close (the owner), and the trail (maximal
/// session-token suffix trimmed to begin with a start or close token).
/// The entry is every token after the owner and before the trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InlineCloseSplit {
    pub(crate) lead_len: usize,
    pub(crate) owner_index: usize,
    pub(crate) trail_start: usize,
}

/// Split a parent line's tokens into lead/owner/entry/trail for an inline
/// Work Log entry. Returns `None` when the line holds no inline entry:
/// fewer than two tokens, an all-session chain (today's chain path), an
/// empty lead, or no whole-item close in the lead. Both the execution and
/// editor paths share this split through [`split_capture_draft`], so they
/// cannot disagree. The entry is never empty when `Some`: the token after
/// the lead is not a session token.
pub(crate) fn split_inline_close_tokens(
    tokens: &[Token<'_>],
) -> Option<InlineCloseSplit> {
    if tokens.len() < 2 {
        return None;
    }
    if tokens.iter().enumerate().all(|(index, token)| {
        is_session_chain_token_at(token.text, index, tokens)
    }) {
        return None;
    }
    let lead_len = tokens
        .iter()
        .enumerate()
        .take_while(|(index, token)| {
            is_session_chain_token_at(token.text, *index, tokens)
        })
        .count();
    if lead_len == 0 {
        return None;
    }
    let owner_index = tokens[..lead_len]
        .iter()
        .enumerate()
        .rev()
        .find(|(index, token)| {
            is_chain_close_token(token.text)
                && is_session_chain_token_at(token.text, *index, tokens)
        })
        .map(|(index, _)| index)?;
    let suffix_len = tokens
        .iter()
        .enumerate()
        .rev()
        .take_while(|(index, token)| {
            is_session_chain_token_at(token.text, *index, tokens)
        })
        .count();
    let mut trail_start = tokens.len() - suffix_len;
    while trail_start < tokens.len()
        && !is_trail_head_token(tokens[trail_start].text)
    {
        trail_start += 1;
    }
    if owner_index + 1 >= trail_start {
        return None;
    }
    Some(InlineCloseSplit {
        lead_len,
        owner_index,
        trail_start,
    })
}

/// Push one blank-line-separated item. When the parent line is a session
/// chain, push one single-token item per operator instead: each synthetic
/// item holds a single [`ItemLine`] over that token's absolute range on the
/// physical line, with sequential `index` numbering across the draft. Child
/// lines attach to the line's `x` item — or to the last `x` when the line
/// closes twice — extending its `lines`, `end`, and `line_end`. With no `x`
/// on the line, children still attach to the last token's item, so the last
/// token's family parser reports its existing shape error.
///
/// A parent line with an inline Work Log entry (`x wired the lexer`)
/// splits into one item per lead token before the owner, then the owner
/// item carrying the entry, then one item per trail token. The owner item's
/// single [`ItemLine`] is the contiguous slice from the owner token's start
/// through the entry's last token, so the close parser sees exactly
/// `x… <entry>`. Child lines attach to the owner, so mixing entry and
/// bullets reports the mixing error. With no siblings the result is one
/// item over the whole line, as today.
///
/// A chain whose `x` is not last nests its item ranges: the close item's
/// range runs from its token through its last bullet, so it contains the
/// ranges of the later tokens on the parent line. An inline owner never
/// nests siblings: its range ends at the entry (or its last child). Item
/// ranges therefore nest or stay disjoint; they never partially overlap.
fn line_has_sase_gesture(line: &RawLine<'_>) -> bool {
    super::directive::scan_sase_tail_in_line(line.text, line.start).is_some()
        || super::directive::scan_line_with_sase(
            line.text, line.start, None, true,
        )
        .iter()
        .any(super::directive::is_sase_occurrence)
}

/// A URL-list row that names its own parent: one URL and one ordinary
/// `@route` before or after it, with an optional `%l` anywhere, as the
/// one-line reference grammar reads them. Splicing ` @<route>` at a
/// `ref_parent_required` offset writes exactly this row, so the rows around
/// it must stay separate items. A bare `@`, a second route, a suffixed
/// route, or another word is not one.
fn is_routed_url_list_line(line: &str) -> bool {
    if line.starts_with(char::is_whitespace) {
        return false;
    }
    let mut tokens = line.split_whitespace().collect::<Vec<_>>();
    if let Some(listen) = tokens.iter().position(|token| *token == "%l") {
        tokens.remove(listen);
    }
    let [first, last] = tokens.as_slice() else {
        return false;
    };
    let is_row = |url: &str, route: &str| {
        is_url_list_line(url) && super::item::plain_ref_route(route).is_some()
    };
    is_row(first, last) || is_row(last, first)
}

fn push_capture_item_elements<'a>(
    items: &mut Vec<CaptureItem<'a>>,
    elements: &mut Vec<DraftElement<'a>>,
    source: &'a str,
    allow_lists: bool,
    sase_blocks: bool,
) {
    if elements.is_empty() {
        return;
    }
    let has_fence = elements
        .iter()
        .any(|elem| matches!(elem, DraftElement::Fence(_)));
    if allow_lists
        && let Some(DraftElement::Line(first)) = elements.first()
        && let Some(header) = detect_list_header(&first.raw)
    {
        push_list_items_elements(items, elements, source, header);
        return;
    }

    let mut current = Vec::new();
    let mut fences = Vec::new();
    let mut recipe_lines = Vec::new();
    for elem in std::mem::take(elements) {
        match elem {
            DraftElement::Line(line) => current.push(line),
            DraftElement::Fence(fence) => fences.push(fence),
            DraftElement::RecipeLine(recipe) => recipe_lines.push(recipe),
        }
    }

    if has_fence || !recipe_lines.is_empty() {
        let (start, end, line_start, line_end) =
            span_bounds(&current, &fences, &recipe_lines);
        items.push(CaptureItem {
            source,
            index: items.len(),
            start,
            end,
            line_start,
            line_end,
            lines: current,
            list: None,
            sase_fences: fences,
            sase_recipe_lines: recipe_lines,
        });
        return;
    }

    let Some(first) = current.first().copied() else {
        return;
    };
    if sase_blocks && line_has_sase_gesture(&first.raw) {
        let last = current.last().copied().expect("nonempty item");
        items.push(CaptureItem {
            source,
            index: items.len(),
            start: first.raw.start,
            end: last.raw.end,
            line_start: first.line_number,
            line_end: last.line_number,
            lines: current,
            list: None,
            sase_fences: Vec::new(),
            sase_recipe_lines: Vec::new(),
        });
        return;
    }

    // A blank-line-free block of two or more URL-list lines splits into one
    // item per line. The test is purely lexical, so parse, preview, and
    // submit always agree; each item classifies on its own later. A forced
    // destination keeps `@route` literal, so only the bare rows split there.
    if current.len() >= 2
        && current.iter().all(|line| {
            let text = super::type_marker::masked_line(&line.raw);
            is_url_list_line(&text)
                || (allow_lists && is_routed_url_list_line(&text))
        })
    {
        for line in current {
            items.push(CaptureItem {
                source,
                index: items.len(),
                start: line.raw.start,
                end: line.raw.end,
                line_start: line.line_number,
                line_end: line.line_number,
                lines: vec![line],
                list: None,
                sase_fences: Vec::new(),
                sase_recipe_lines: Vec::new(),
            });
        }
        return;
    }
    if let Some(tokens) = session_chain_tokens(&first.raw) {
        let rest: Vec<ItemLine<'a>> = current[1..].to_vec();
        let last_child = rest.last().copied();
        let type_markers =
            super::type_marker::scan_line(first.raw.text, first.raw.start)
                .into_iter()
                .filter(|occurrence| occurrence.is_marker())
                .collect::<Vec<_>>();
        let leading_marker_start = type_markers
            .iter()
            .filter(|marker| marker.span().end <= tokens[0].start)
            .map(|marker| marker.span().start)
            .min();
        let trailing_marker_end = type_markers
            .iter()
            .filter(|marker| marker.span().start >= tokens.last().unwrap().end)
            .map(|marker| marker.span().end)
            .max();
        let owner = tokens
            .iter()
            .rposition(|token| is_chain_close_token(token.text))
            .unwrap_or(tokens.len() - 1);
        for (position, token) in tokens.iter().copied().enumerate() {
            let is_owner = position == owner;
            let start = if position == 0 {
                leading_marker_start.unwrap_or(token.start)
            } else {
                token.start
            };
            let end = if position + 1 == tokens.len() {
                trailing_marker_end.unwrap_or(token.end)
            } else {
                token.end
            };
            let token_line = ItemLine {
                raw: RawLine {
                    text: &source[start..end],
                    start,
                    end,
                },
                line_number: first.line_number,
            };
            if is_owner {
                let mut lines = vec![token_line];
                lines.extend(rest.iter().copied());
                let (base_end, line_end) = match last_child {
                    Some(child) => (child.raw.end, child.line_number),
                    None => (token.end, first.line_number),
                };
                let item_end = base_end.max(end).max(token.end);
                items.push(CaptureItem {
                    source,
                    index: items.len(),
                    start,
                    end: item_end,
                    line_start: first.line_number,
                    line_end,
                    lines,
                    list: None,
                    sase_fences: Vec::new(),
                    sase_recipe_lines: Vec::new(),
                });
            } else {
                items.push(CaptureItem {
                    source,
                    index: items.len(),
                    start,
                    end,
                    line_start: first.line_number,
                    line_end: first.line_number,
                    lines: vec![token_line],
                    list: None,
                    sase_fences: Vec::new(),
                    sase_recipe_lines: Vec::new(),
                });
            }
        }
        return;
    }
    let parent_tokens = merge_past_literal_tokens(
        &first.raw,
        super::type_marker::masked_tokens(&first.raw),
    );
    if let Some(split) = split_inline_close_tokens(&parent_tokens) {
        let lead_before = &parent_tokens[..split.owner_index];
        let trail = &parent_tokens[split.trail_start..];
        let type_markers =
            super::type_marker::scan_line(first.raw.text, first.raw.start)
                .into_iter()
                .filter(|occurrence| occurrence.is_marker())
                .collect::<Vec<_>>();
        let leading_marker_start = type_markers
            .iter()
            .filter(|marker| marker.span().end <= parent_tokens[0].start)
            .map(|marker| marker.span().start)
            .min();
        let trailing_marker_end = type_markers
            .iter()
            .filter(|marker| {
                marker.span().start >= parent_tokens.last().unwrap().end
            })
            .map(|marker| marker.span().end)
            .max();
        // No siblings: one item over the whole line, as today. The close
        // parser lexes the tail as the inline entry.
        if lead_before.is_empty() && trail.is_empty() {
            let last = current.last().copied().expect("nonempty item");
            items.push(CaptureItem {
                source,
                index: items.len(),
                start: first.raw.start,
                end: last.raw.end,
                line_start: first.line_number,
                line_end: last.line_number,
                lines: current,
                list: None,
                sase_fences: Vec::new(),
                sase_recipe_lines: Vec::new(),
            });
            return;
        }
        let rest: Vec<ItemLine<'a>> = current[1..].to_vec();
        let last_child = rest.last().copied();
        for (position, token) in lead_before.iter().copied().enumerate() {
            let start = if position == 0 {
                leading_marker_start.unwrap_or(token.start)
            } else {
                token.start
            };
            let token_line = ItemLine {
                raw: RawLine {
                    text: &source[start..token.end],
                    start,
                    end: token.end,
                },
                line_number: first.line_number,
            };
            items.push(CaptureItem {
                source,
                index: items.len(),
                start,
                end: token.end,
                line_start: first.line_number,
                line_end: first.line_number,
                lines: vec![token_line],
                list: None,
                sase_fences: Vec::new(),
                sase_recipe_lines: Vec::new(),
            });
        }
        let owner = parent_tokens[split.owner_index];
        let entry_last = parent_tokens[split.trail_start - 1];
        let owner_start = if lead_before.is_empty() {
            leading_marker_start.unwrap_or(owner.start)
        } else {
            owner.start
        };
        let owner_line_end = if trail.is_empty() {
            trailing_marker_end.unwrap_or(entry_last.end)
        } else {
            entry_last.end
        };
        let owner_rel_start = owner_start - first.raw.start;
        let entry_rel_end = owner_line_end - first.raw.start;
        let owner_text = &first.raw.text[owner_rel_start..entry_rel_end];
        let owner_line = ItemLine {
            raw: RawLine {
                text: owner_text,
                start: owner_start,
                end: owner_line_end,
            },
            line_number: first.line_number,
        };
        {
            let mut lines = vec![owner_line];
            lines.extend(rest.iter().copied());
            let (end, line_end) = match last_child {
                Some(child) => {
                    (child.raw.end.max(owner_line_end), child.line_number)
                }
                None => (owner_line_end, first.line_number),
            };
            items.push(CaptureItem {
                source,
                index: items.len(),
                start: owner_start,
                end,
                line_start: first.line_number,
                line_end,
                lines,
                list: None,
                sase_fences: Vec::new(),
                sase_recipe_lines: Vec::new(),
            });
        }
        for (position, token) in trail.iter().copied().enumerate() {
            let end = if position + 1 == trail.len() {
                trailing_marker_end.unwrap_or(token.end)
            } else {
                token.end
            };
            let token_line = ItemLine {
                raw: RawLine {
                    text: &source[token.start..end],
                    start: token.start,
                    end,
                },
                line_number: first.line_number,
            };
            items.push(CaptureItem {
                source,
                index: items.len(),
                start: token.start,
                end,
                line_start: first.line_number,
                line_end: first.line_number,
                lines: vec![token_line],
                list: None,
                sase_fences: Vec::new(),
                sase_recipe_lines: Vec::new(),
            });
        }
        return;
    }
    if allow_lists && let Some(header) = detect_list_header(&first.raw) {
        let mut restored =
            current.into_iter().map(DraftElement::Line).collect();
        push_list_items_elements(items, &mut restored, source, header);
        return;
    }
    let last = current.last().copied().expect("nonempty item");
    items.push(CaptureItem {
        source,
        index: items.len(),
        start: first.raw.start,
        end: last.raw.end,
        line_start: first.line_number,
        line_end: last.line_number,
        lines: current,
        list: None,
        sase_fences: Vec::new(),
        sase_recipe_lines: Vec::new(),
    });
}

/// One authored continuation line after its list marker has been stripped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuthoredLine<'a> {
    pub(crate) body: &'a str,
    pub(crate) body_start: usize,
    pub(crate) depth: AuthoredDepth,
}

/// The shared physical-line classifier for authored capture children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthoredLineClass<'a> {
    EmptyOrPlaceholder,
    Item(AuthoredLine<'a>),
    Invalid,
}

/// The authored-level cap for every reader that gives each level a fixed
/// meaning: records, Work Logs, question answers, `- #Section` groups, and
/// notebook creation, plus every first-level-only rule. Everywhere else
/// bullets nest freely, and the lexical helpers (selectors, type markers,
/// directives, dependencies, target runs, child-line completion, and typing
/// aliases) read them through `req_bullets::admitted_authored_lines`, so
/// they agree with the parsers.
pub(crate) const TWO_LEVEL_CAP: u8 = 2;

/// Classify one physical continuation line at any authored level. A real
/// item is a `-`/`*`/`+` bullet behind exactly `2·(L−1)` ASCII spaces,
/// which is level `L`, up to [`AuthoredDepth::MAX_LEVEL`]. Whitespace-only
/// rows are batch separators before strict item parsing reaches this
/// classifier; when classified directly, they and marker-only placeholder
/// rows at any indentation up to the deepest level are harmless. Every other
/// nonempty shape, including odd indentation, tabs, and mixed prefixes, is
/// invalid.
pub(crate) fn classify_authored_line<'a>(
    line: RawLine<'a>,
) -> AuthoredLineClass<'a> {
    classify_authored_line_capped(line, AuthoredDepth::MAX_LEVEL)
}

/// [`classify_authored_line`] with every level above `max_level`
/// classified `Invalid`. With [`TWO_LEVEL_CAP`] it accepts exactly a
/// column-zero bullet and the same bullet behind two spaces.
pub(crate) fn classify_authored_line_capped<'a>(
    line: RawLine<'a>,
    max_level: u8,
) -> AuthoredLineClass<'a> {
    if line.text.trim().is_empty() {
        return AuthoredLineClass::EmptyOrPlaceholder;
    }

    if let Some((depth, body_offset, body)) =
        strip_authored_bullet(line.text, max_level)
    {
        if body.trim().is_empty() {
            return AuthoredLineClass::EmptyOrPlaceholder;
        }
        return AuthoredLineClass::Item(AuthoredLine {
            body,
            body_start: line.start + body_offset,
            depth,
        });
    }

    if is_marker_only_placeholder(line.text, max_level) {
        return AuthoredLineClass::EmptyOrPlaceholder;
    }

    AuthoredLineClass::Invalid
}

/// Recognize a bullet behind an even run of ASCII spaces at a level no
/// deeper than `max_level` (nor [`AuthoredDepth::MAX_LEVEL`]) and return
/// its depth plus the raw body after the separator run, as
/// [`strip_bullet_marker_at`] does at that prefix.
pub(crate) fn strip_authored_bullet(
    line_text: &str,
    max_level: u8,
) -> Option<(AuthoredDepth, usize, &str)> {
    let spaces = line_text.bytes().take_while(|byte| *byte == b' ').count();
    if spaces % 2 != 0 {
        return None;
    }
    let level = u8::try_from(spaces / 2 + 1).ok()?;
    if level > max_level {
        return None;
    }
    let depth = AuthoredDepth::from_level(level)?;
    let (body_offset, body) = strip_bullet_marker_at(line_text, spaces)?;
    Some((depth, body_offset, body))
}

/// Recognize a list marker at a fixed byte prefix of ASCII spaces and
/// return the raw body after the contiguous separator run. `prefix_len ==
/// 2` accepts exactly two leading spaces; one, three, a tab, or deeper
/// indentation all fail.
pub(super) fn strip_bullet_marker_at(
    line_text: &str,
    prefix_len: usize,
) -> Option<(usize, &str)> {
    let prefix = line_text.as_bytes().get(..prefix_len)?;
    if !prefix.iter().all(|byte| *byte == b' ') {
        return None;
    }

    let marker = *line_text.as_bytes().get(prefix_len)?;
    if !matches!(marker, b'-' | b'*' | b'+') {
        return None;
    }
    let separator_index = prefix_len + 1;
    let separator = *line_text.as_bytes().get(separator_index)?;
    if !matches!(separator, b' ' | b'\t') {
        return None;
    }

    let bytes = line_text.as_bytes();
    let mut end = separator_index + 1;
    while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
        end += 1;
    }
    Some((end, &line_text[end..]))
}

/// A bullet marker with nothing after it, no further in than `max_level`.
/// Odd indentation is fine, since the row says nothing yet.
fn is_marker_only_placeholder(line_text: &str, max_level: u8) -> bool {
    let spaces = line_text.bytes().take_while(|byte| *byte == b' ').count();
    spaces <= 2 * usize::from(max_level.saturating_sub(1))
        && marker_only_placeholder_after_prefix(line_text, spaces)
}

pub(super) fn marker_only_placeholder_after_prefix(
    line_text: &str,
    prefix_len: usize,
) -> bool {
    let bytes = line_text.as_bytes();
    let Some(prefix) = bytes.get(..prefix_len) else {
        return false;
    };
    if !prefix.iter().all(|byte| *byte == b' ') {
        return false;
    }
    let Some(marker) = bytes.get(prefix_len) else {
        return false;
    };
    matches!(marker, b'-' | b'*' | b'+')
        && bytes[prefix_len + 1..]
            .iter()
            .all(|byte| matches!(byte, b' ' | b'\t'))
}

#[cfg(test)]
pub(crate) fn parse_capture_text_with_options(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<ParsedCaptureText, String> {
    // Forced destinations keep `@tokens` literal, so no header is
    // recognized there.
    let allow_lists = options.recognize_lists
        && forced_route.is_none()
        && forced_section.is_none();
    let draft =
        split_capture_draft_inner(raw_text, allow_lists, options.sase_blocks);
    if draft.items.is_empty() {
        let global = resolve_global_declaration_strict(&draft.declarations)?;
        return Err(if global.is_some() {
            missing_capture_item_error()
        } else {
            missing_text_error()
        });
    }
    let draft_global = peek_draft_global_with_sase(&draft, options.sase_blocks)
        .map_err(|error| error.message)?;
    let options = options
        .with_global(draft_global.is_some())
        .with_global_route(
            draft_global.as_ref().map(|global| global.route.as_str()),
        );

    // A `>` line is a transfer whatever its destination, so transfers claim
    // before notebooks and records.
    // Singleton parsing claims transfers and merge-ins exactly like the
    // draft parser but keeps ordinary items on the unfanned singleton parser.
    let mut item_outcomes = Vec::new();
    for item in &draft.items {
        refuse_misplaced_task_tag(item, options.sase_blocks)
            .map_err(|error| error.message)?;
        if let Some(outcomes) =
            parse_transfer_claim(item, forced_route, forced_section, &options)
                .map_err(|error| error.message)?
        {
            item_outcomes.extend(outcomes);
            continue;
        }
        if let Some(outcomes) = super::notebook::claim_notebook_members(
            item,
            forced_route,
            forced_section,
            &options,
        )
        .map_err(|error| error.message)?
        {
            item_outcomes.extend(outcomes);
            continue;
        }
        if let Some(outcome) = super::record::claim_strict_record(
            item,
            forced_route,
            forced_section,
            &options,
        )
        .map_err(|error| error.message)?
        {
            item_outcomes.push(outcome);
            continue;
        }
        if let Some(outcome) =
            claim_question_answer(item, forced_route, forced_section, &options)
                .map_err(|error| error.message)?
        {
            item_outcomes.push(outcome);
            continue;
        }
        if let Some(outcomes) =
            parse_escaped_transfer(item, forced_route, forced_section, &options)
                .map_err(|error| error.message)?
        {
            item_outcomes.extend(outcomes);
            continue;
        }
        match parse_merge_claim(item, forced_route, forced_section, &options)
            .map_err(|error| error.message)?
        {
            Some(outcomes) => item_outcomes.extend(outcomes),
            None => item_outcomes.push(
                parse_capture_item(
                    item,
                    forced_route,
                    forced_section,
                    &options,
                    None,
                )
                .map_err(|error| error.message)?,
            ),
        }
    }
    let mut declarations = draft.declarations;
    for outcome in &item_outcomes {
        declarations.extend(outcome.declarations.iter().copied());
    }
    let global = resolve_global_declaration_strict(&declarations)?;
    if item_outcomes.len() > 1 {
        return Err(
            "capture text contains multiple blank-line-separated items"
                .to_string(),
        );
    }

    let mut outcome = item_outcomes.into_iter().next().expect("one item");
    // A plain `@@route` upgrades a default (routeless) Ref to its global
    // parent; an explicit local `@route` or forced `-r` keeps local precedence.
    if let Some(global) = &global
        && matches!(outcome.parsed.kind, CaptureKind::Ref(_))
        && outcome.parsed.route.is_none()
    {
        outcome.parsed.route = Some(global.route.clone());
    }
    if forced_route.is_none()
        && let Some(global) = &global
    {
        let inheritable = outcome.parsed.route.is_none()
            && matches!(outcome.parsed.kind, CaptureKind::Task);
        inherit_global_destination(&mut outcome.parsed, global);
        if let Some(error) =
            super::type_marker::not_applicable_error(&outcome.parsed)
        {
            return Err(error);
        }
        finish_item_dependency_target(&mut outcome.parsed, inheritable)?;
    } else {
        finish_item_dependency_target(&mut outcome.parsed, false)?;
    }
    Ok(outcome.parsed)
}

/// A template-aware parse failure with its stable JSON code, when the
/// failure is a template refusal. `code` is `None` for ordinary capture
/// errors, which stay generic usage errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TemplateCodedError {
    pub(crate) code: Option<&'static str>,
    pub(crate) message: String,
    pub(crate) item: Option<usize>,
    pub(crate) span: Option<(usize, usize)>,
}

impl TemplateCodedError {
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
}

impl From<CaptureItemParseError> for TemplateCodedError {
    fn from(error: CaptureItemParseError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            item: error.item,
            span: error.span,
        }
    }
}

#[cfg(test)]
pub(crate) fn parse_capture_draft_with_options(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<ParsedCaptureDraft, String> {
    parse_capture_draft_with_options_coded(
        raw_text,
        forced_route,
        forced_section,
        options,
    )
    .map_err(|error| error.message)
}

pub(crate) fn parse_capture_draft_with_options_coded(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<ParsedCaptureDraft, TemplateCodedError> {
    let analysis = super::template::analyze_for_capture_with_sase(
        raw_text,
        options.record_policy,
        options.sase_blocks,
    );
    if analysis.directive.is_some() {
        if let Some(block) = analysis.block.as_ref()
            && block.definition_lines(raw_text).iter().any(|line| {
                detect_list_header(&RawLine {
                    text: line,
                    start: 0,
                    end: line.len(),
                })
                .is_some()
            })
        {
            return Err(TemplateCodedError::coded(
                "template_list",
                template_list_error(),
            ));
        }
        if let Some(first_issue) = analysis.issues.first() {
            if let Some(row) =
                super::template::row_number_for_issue(&analysis, first_issue)
                && let Some(execution) = first_leading_execution_error(
                    raw_text,
                    &analysis,
                    row,
                    forced_route,
                    forced_section,
                    options,
                )
            {
                return Err(execution);
            }
            return Err(TemplateCodedError::coded(
                first_issue.code(),
                first_issue.message(),
            ));
        }
        let Some(expansion) =
            super::template::expand_with_analysis(raw_text, &analysis)
                .map_err(|issue| {
                    TemplateCodedError::coded(issue.code(), issue.message())
                })?
        else {
            // A missing definition is already reported as a language
            // issue above; reaching here means an ordinary draft.
            return parse_ordinary_draft(
                raw_text,
                forced_route,
                forced_section,
                options,
            )
            .map_err(TemplateCodedError::from);
        };
        return parse_template_expansion(
            expansion,
            forced_route,
            forced_section,
            options,
        );
    }
    if let Some(expansion) = super::template::expand_with_analysis(
        raw_text, &analysis,
    )
    .map_err(|issue| TemplateCodedError::coded(issue.code(), issue.message()))?
    {
        return parse_template_expansion(
            expansion,
            forced_route,
            forced_section,
            options,
        );
    }
    parse_ordinary_draft(raw_text, forced_route, forced_section, options)
        .map_err(TemplateCodedError::from)
}

#[cfg(test)]
pub(crate) fn parse_capture_text_line_owned(
    raw_text: &str,
) -> Result<ParsedCaptureText, String> {
    let options = CaptureParseOptions::routing_off();
    let draft = split_capture_draft(raw_text);
    if draft.items.is_empty() {
        return Err(missing_text_error());
    }
    if draft.items.len() > 1 {
        return Err(
            "capture text contains multiple blank-line-separated items"
                .to_string(),
        );
    }
    parse_capture_item(&draft.items[0], None, None, &options, None)
        .map(|outcome| outcome.parsed)
        .map_err(|error| error.message)
}

#[cfg(test)]
pub(crate) fn parse_capture_draft_line_owned(
    raw_text: &str,
) -> Result<Vec<ParsedCaptureItem>, String> {
    parse_capture_draft_line_owned_with(
        &CaptureParseOptions::routing_off(),
        raw_text,
    )
}

#[cfg(test)]
pub(crate) fn parse_capture_draft_line_owned_with(
    options: &CaptureParseOptions<'_>,
    raw_text: &str,
) -> Result<Vec<ParsedCaptureItem>, String> {
    let draft = split_capture_draft_inner(raw_text, true, options.sase_blocks);
    if draft.items.is_empty() {
        return Err(missing_text_error());
    }
    draft
        .items
        .iter()
        .map(|item| {
            parse_capture_item(item, None, None, options, None)
                .map(|outcome| ParsedCaptureItem {
                    index: outcome.index,
                    start: outcome.start,
                    end: outcome.end,
                    line_start: outcome.line_start,
                    line_end: outcome.line_end,
                    parsed: outcome.parsed,
                    list: outcome.list,
                    template_row: None,
                    ref_source: None,
                    fanout: outcome.fanout,
                })
                .map_err(|error| error.message)
        })
        .collect()
}

/// After section-bullet fan-out, list `position`/`count` must count
/// emitted notes rather than first-level selector bullets.
fn recount_list_notes(outcomes: &mut [ParsedCaptureItemOutcome<'_>]) {
    use std::collections::{HashMap, HashSet};
    let mut fanout_headers = HashSet::new();
    for outcome in outcomes.iter() {
        let Some(list) = outcome.list.as_ref() else {
            continue;
        };
        if outcome.fanout.is_some() {
            fanout_headers.insert(list.header_start);
        }
    }
    if fanout_headers.is_empty() {
        return;
    }
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for outcome in outcomes.iter() {
        let Some(list) = outcome.list.as_ref() else {
            continue;
        };
        if list.ownerless || !fanout_headers.contains(&list.header_start) {
            continue;
        }
        *counts.entry(list.header_start).or_default() += 1;
    }
    let mut seen: HashMap<usize, usize> = HashMap::new();
    for outcome in outcomes.iter_mut() {
        let Some(list) = outcome.list.as_mut() else {
            continue;
        };
        if list.ownerless || !fanout_headers.contains(&list.header_start) {
            continue;
        }
        let count = counts.get(&list.header_start).copied().unwrap_or(0);
        let position = seen.entry(list.header_start).or_default();
        *position += 1;
        list.position = *position;
        list.count = count;
    }
}

fn parse_ordinary_draft(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<ParsedCaptureDraft, CaptureItemParseError> {
    // Forced destinations keep `@tokens` literal, so no header is
    // recognized there.
    let allow_lists = options.recognize_lists
        && forced_route.is_none()
        && forced_section.is_none();
    let draft =
        split_capture_draft_inner(raw_text, allow_lists, options.sase_blocks);
    if draft.items.is_empty() {
        let global = resolve_global_declaration_strict(&draft.declarations)?;
        return Err(if global.is_some() {
            missing_capture_item_error()
        } else {
            missing_text_error()
        }
        .into());
    }
    if options.recognize_lists
        && !options.explicit_destination
        && forced_route.is_none()
        && forced_section.is_none()
        && let Some(scopes) = options.route_scopes
    {
        for item in &draft.items {
            if let Some(scope) = route_scope_tokens_for_item_with_sase(
                item,
                scopes,
                options.sase_blocks,
            )
            .first()
            {
                let mut error = route_scope_refusal(scope);
                error.item = Some(item.index + 1);
                return Err(error);
            }
        }
    }
    let draft_global =
        peek_draft_global_with_sase(&draft, options.sase_blocks)?;
    let options = options
        .with_global(draft_global.is_some())
        .with_global_route(
            draft_global.as_ref().map(|global| global.route.as_str()),
        );

    let mut item_outcomes = Vec::new();
    for item in &draft.items {
        let outcomes = parse_capture_item_members(
            item,
            forced_route,
            forced_section,
            &options,
        )
        .and_then(refuse_pending_clip)
        .map_err(|error| capture_item_error_at(item, error))?;
        item_outcomes.extend(outcomes);
    }
    recount_list_notes(&mut item_outcomes);
    // Standalone trailing `^id` naming (grammar 53), phase one: a task
    // item with no inline `@route` marker (the route is still unset here;
    // `@@` inheritance runs below) claims a valid trailing `^id`. The
    // body is stripped now but the kind flips after inheritance, so the
    // `@@` route and the inheritable dependency target resolve exactly
    // like an unmarked task. Prose keeps a lone `^`, an invalid charset,
    // and `\^id`.
    let mut standalone_ids: Vec<(usize, String)> = Vec::new();
    for outcome in &mut item_outcomes {
        if !matches!(outcome.parsed.kind, CaptureKind::Task)
            || outcome.parsed.route.is_some()
        {
            continue;
        }
        match super::draft_refs::standalone_caret_id(&outcome.parsed.body) {
            None => {}
            Some(super::draft_refs::StandaloneCaretId::Reserved) => {
                return Err(CaptureItemParseError::coded(
                    "invalid_project_task_id",
                    format!(
                        "capture item {} starting on line {}: {}",
                        outcome.index + 1,
                        outcome.line_start,
                        super::project_tasks::reserved_project_task_id_error(
                            "prj",
                        ),
                    ),
                ));
            }
            Some(super::draft_refs::StandaloneCaretId::Named {
                body,
                block_id,
            }) => {
                outcome.parsed.body = body;
                standalone_ids.push((outcome.index, block_id));
            }
        }
    }
    // A second `- ^^` anywhere in the draft names the first line, across
    // items. Per-item duplicates already refused above.
    {
        let mut first_choice_line: Option<usize> = None;
        for outcome in &item_outcomes {
            for sub_bullet in &outcome.parsed.sub_bullets {
                let Some(choice) = sub_bullet.move_choice.as_ref() else {
                    continue;
                };
                let line = raw_text[..choice.range.0.min(raw_text.len())]
                    .matches('\n')
                    .count()
                    + 1;
                if let Some(first) = first_choice_line {
                    let inner =
                        super::move_bullet::move_choice_duplicate_error(first);
                    return Err(CaptureItemParseError::coded(
                        "move_choice_duplicate",
                        format!(
                            "capture item {} starting on line {}: {}",
                            outcome.index + 1,
                            outcome.line_start,
                            inner,
                        ),
                    ));
                }
                first_choice_line = Some(line);
            }
        }
    }

    let mut answered = item_outcomes.iter().filter(|outcome| {
        matches!(
            outcome.parsed.kind,
            CaptureKind::TaskComplete {
                answer: Some(_),
                ..
            }
        )
    });
    if let (Some(first), Some(second)) = (answered.next(), answered.next()) {
        return Err(CaptureItemParseError::coded(
            super::question_answer::INVALID_QUESTION_ANSWER,
            format!(
                "capture item {} starting on line {}: {}",
                second.index + 1,
                second.line_start,
                super::question_answer::second_answer_error(first.line_start),
            ),
        ));
    }

    let mut declarations = draft.declarations;
    let mut seen_declarations = std::collections::HashSet::new();
    for outcome in &item_outcomes {
        for declaration in &outcome.declarations {
            let span = (declaration.token.start, declaration.token.end);
            if seen_declarations.insert(span) {
                declarations.push(*declaration);
            }
        }
    }
    let global = resolve_global_declaration_strict(&declarations)?;
    // A plain `@@route` upgrades default (routeless) Refs to the global
    // parent; explicit local `@route` and forced `-r` keep local precedence.
    if let Some(global_ref) = &global {
        for outcome in &mut item_outcomes {
            if matches!(outcome.parsed.kind, CaptureKind::Ref(_))
                && outcome.parsed.route.is_none()
            {
                outcome.parsed.route = Some(global_ref.route.clone());
            }
        }
    }
    let mut warnings = capture_shadow_warnings(&item_outcomes);
    let mut seen_warnings = std::collections::HashSet::new();
    warnings.retain(|warning| seen_warnings.insert(warning.clone()));

    check_list_duplicate_ids(&item_outcomes)?;
    let mut items = Vec::with_capacity(item_outcomes.len());
    for mut outcome in item_outcomes.drain(..) {
        if forced_route.is_none()
            && let Some(global) = &global
        {
            let inheritable = outcome.parsed.route.is_none()
                && matches!(outcome.parsed.kind, CaptureKind::Task);
            inherit_global_destination(&mut outcome.parsed, global);
            if let Some(error) =
                super::type_marker::not_applicable_error(&outcome.parsed)
            {
                return Err(CaptureItemParseError {
                    code: Some("type_marker_not_applicable"),
                    message: format!(
                        "capture item {} starting on line {}: {error}",
                        outcome.index + 1,
                        outcome.line_start
                    ),
                    item: None,
                    span: None,
                });
            }
            finish_item_dependency_target(&mut outcome.parsed, inheritable)
                .map_err(|message| {
                    format!(
                        "capture item {} starting on line {}: {message}",
                        outcome.index + 1,
                        outcome.line_start
                    )
                })?;
        } else {
            finish_item_dependency_target(&mut outcome.parsed, false).map_err(
                |message| {
                    format!(
                        "capture item {} starting on line {}: {message}",
                        outcome.index + 1,
                        outcome.line_start
                    )
                },
            )?;
        }
        let ref_source = if matches!(outcome.parsed.kind, CaptureKind::Ref(_)) {
            if forced_route.is_some()
                || outcome.local_destination_marker.is_some()
            {
                Some(crate::native::capture_language::RefParentSource::Explicit)
            } else if outcome.parsed.route.is_some() {
                Some(crate::native::capture_language::RefParentSource::Global)
            } else {
                Some(crate::native::capture_language::RefParentSource::Default)
            }
        } else {
            None
        };
        let list = outcome.list.clone();
        items.push(ParsedCaptureItem {
            index: outcome.index,
            start: outcome.start,
            end: outcome.end,
            line_start: outcome.line_start,
            line_end: outcome.line_end,
            parsed: outcome.parsed,
            list,
            ref_source,
            template_row: None,
            fanout: outcome.fanout,
        });
    }
    // Standalone trailing `^id` naming, phase two: flip the claimed
    // items to `TaskWithBlockId` now that routing settled. The task's own
    // relationships name the same ID, as they do for `@route^id`.
    for (claimed, block_id) in standalone_ids {
        if let Some(item) = items.iter_mut().find(|item| item.index == claimed)
        {
            if let Some(target) = item.parsed.dependency_target.as_mut() {
                target.block_id = Some(block_id.clone());
            }
            item.parsed.kind = CaptureKind::TaskWithBlockId { block_id };
        }
    }
    // A nested row's trailing `^` is settled last, once every item's kind and
    // route are final.
    for item in &mut items {
        super::row_ids::settle_execution_rows(
            &mut item.parsed,
            item.list.is_some(),
        )
        .map_err(|message| {
            CaptureItemParseError::coded(
                "invalid_project_task_id",
                format!(
                    "capture item {} starting on line {}: {message}",
                    item.index + 1,
                    item.line_start,
                ),
            )
        })?;
    }
    // Past stacks: maximal runs of consecutive Past items, across same-line
    // chains and blank-line boundaries. Every other item interrupts runs.
    // Invalid items already returned errors above, so every Past here is
    // valid; still, only Past kinds join runs. Pin diagnostics are usage
    // errors on the offending item.
    {
        let members: Vec<super::past::PastStackMember<'_>> = items
            .iter()
            .map(|it| match &it.parsed.kind {
                CaptureKind::PomodoroPast { spec } => {
                    super::past::PastStackMember {
                        blocks: Some(spec.blocks),
                        edge: spec.segment.as_ref().map(|s| s.edge),
                        segment_raw: spec
                            .segment
                            .as_ref()
                            .map(|s| s.raw.as_str()),
                        raw_token: spec.raw.as_str(),
                    }
                }
                _ => super::past::PastStackMember {
                    blocks: None,
                    edge: None,
                    segment_raw: None,
                    raw_token: "",
                },
            })
            .collect();
        let (stacks, diagnostics) = super::past::compute_past_stacks(&members);
        for (it, st) in items.iter_mut().zip(stacks) {
            if let CaptureKind::PomodoroPast { spec } = &mut it.parsed.kind {
                spec.stack = st;
            }
        }
        if let Some((idx, message)) = diagnostics.into_iter().next() {
            let item = &items[idx];
            return Err(CaptureItemParseError::coded(
                "invalid_pomodoro_past",
                format!(
                    "capture item {} starting on line {}: {}",
                    item.index + 1,
                    item.line_start,
                    message
                ),
            ));
        }
    }

    Ok(ParsedCaptureDraft {
        global,
        items,
        warnings,
        template: None,
        expanded_text: None,
    })
}

fn route_scope_refusal(scope: &RouteScopeToken<'_>) -> CaptureItemParseError {
    let (article, kind, target) = match scope.kind {
        RouteScopeKind::Album => ("an", "album", "album"),
        RouteScopeKind::Notebook => ("a", "notebook", "notebook"),
        RouteScopeKind::Prose => ("a", "prose", "prose note"),
        RouteScopeKind::Leaf => ("a", "leaf-project", "a leaf project"),
        RouteScopeKind::Root => ("a", "root-note", "a root note"),
        RouteScopeKind::Project => ("a", "project", "a project"),
        RouteScopeKind::Area => ("an", "area", "an area"),
    };
    CaptureItemParseError::coded_at(
        "route_scope_unresolved",
        format!(
            "`{}` is {article} {kind} scope: pick {target} from the `@{}` menu",
            scope.token, scope.key
        ),
        Some((scope.start, scope.end)),
    )
}

fn capture_item_error_at(
    item: &CaptureItem<'_>,
    error: CaptureItemParseError,
) -> CaptureItemParseError {
    CaptureItemParseError {
        code: error.code,
        message: format!(
            "capture item {} starting on line {}: {}",
            item.index + 1,
            item.line_start,
            error.message
        ),
        item: error.span.map(|_| item.index + 1),
        span: error.span,
    }
}

/// Refuse an item whose `%c*` no editor expanded. Every capture parses its
/// whole draft before it plans anything, so no clipboard provider has run
/// yet. The item's own refusals come first: a star on a line that takes no
/// `%c` keeps that line's usual sentence.
fn refuse_pending_clip(
    outcomes: Vec<ParsedCaptureItemOutcome<'_>>,
) -> Result<Vec<ParsedCaptureItemOutcome<'_>>, CaptureItemParseError> {
    match outcomes
        .iter()
        .find_map(|outcome| outcome.parsed.pending_clip())
    {
        Some(clip) => Err(CaptureItemParseError::coded(
            super::directive::CLIP_NOT_EXPANDED_CODE,
            super::directive::clip_not_expanded_error(&clip.token()),
        )),
        None => Ok(outcomes),
    }
}

fn refuse_misplaced_task_tag(
    item: &CaptureItem<'_>,
    sase_blocks: bool,
) -> Result<(), CaptureItemParseError> {
    match super::directive::misplaced_task_tags_in_raw_item_with_sase(
        item,
        sase_blocks,
    )
    .into_iter()
    .next()
    {
        Some(misplaced) => Err(CaptureItemParseError::coded_at(
            super::directive::MISPLACED_TASK_TAG_CODE,
            misplaced.message,
            Some((misplaced.span.start, misplaced.span.end)),
        )),
        None => Ok(()),
    }
}

/// Parse a selected run by reusing the ordinary singleton parser for each
/// byte-preserving member view. Every emitted item retains the source item's
/// identity and receives its own fanout context.
fn parse_capture_item_members<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Vec<ParsedCaptureItemOutcome<'a>>, CaptureItemParseError> {
    if options.sase_blocks {
        let sase_pre = super::sase_block::pre_scan_and_mask_item_tails(item);
        let view =
            super::sase_block::masked_item_view(item, &sase_pre.masked_source);
        return parse_capture_item_members_inner(
            item,
            &view,
            Some(&sase_pre),
            forced_route,
            forced_section,
            options,
        );
    }
    parse_capture_item_members_inner(
        item,
        item,
        None,
        forced_route,
        forced_section,
        options,
    )
}

fn parse_capture_item_members_inner<'a>(
    original_item: &CaptureItem<'a>,
    view: &CaptureItem<'_>,
    sase_pre: Option<&super::sase_block::SasePreScan>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Vec<ParsedCaptureItemOutcome<'a>>, CaptureItemParseError> {
    refuse_misplaced_task_tag(view, options.sase_blocks)?;
    let early_outcomes: Option<Vec<ParsedCaptureItemOutcome<'_>>> =
        // A `>` line is a transfer whatever its destination.
        if let Some(outcomes) =
            parse_transfer_claim(view, forced_route, forced_section, options)?
        {
            Some(outcomes)
        } else if let Some(outcomes) = super::notebook::claim_notebook_members(
            view,
            forced_route,
            forced_section,
            options,
        )? {
            Some(outcomes)
        } else if let Some(outcome) = super::record::claim_strict_record(
            view,
            forced_route,
            forced_section,
            options,
        )? {
            Some(vec![outcome])
        } else if let Some(outcome) =
            claim_question_answer(view, forced_route, forced_section, options)?
        {
            Some(vec![outcome])
        } else if let Some(outcomes) = parse_escaped_transfer(
            view,
            forced_route,
            forced_section,
            options,
        )? {
            Some(outcomes)
        } else if let Some(outcomes) =
            parse_merge_claim(view, forced_route, forced_section, options)?
        {
            Some(outcomes)
        } else {
            None
        };
    if let Some(mut outcomes) = early_outcomes {
        if let Some(sase_pre) = sase_pre {
            let directives =
                super::directive::collect_item_with_sase(view, true);
            let sase_scan = super::sase_block::collect_sase_item(
                original_item,
                sase_pre,
                &directives,
                options.agents,
            );
            for outcome in &mut outcomes {
                super::sase_block::finalize_strict_sase_block(
                    &mut outcome.parsed,
                    original_item,
                    &sase_scan,
                    options.forced_task,
                    options.forced_drawer,
                    options.allow_empty_sase_preload,
                )
                .map_err(|(code, msg)| {
                    CaptureItemParseError::coded(code, msg)
                })?;
            }
        }
        return Ok(outcomes
            .into_iter()
            .map(|outcome| {
                rebind_capture_item_declarations(outcome, original_item.source)
            })
            .collect());
    }
    let outcomes = parse_capture_item_members_legacy(
        original_item,
        view,
        sase_pre,
        forced_route,
        forced_section,
        options,
    )?;
    Ok(outcomes)
}

/// Claim a transfer directive before any other claim. Returns `None` when
/// the shared scanner leaves the parent line unclaimed or escaped (or a
/// forced destination keeps the line literal), so callers continue with
/// ordinary item parsing.
fn parse_transfer_claim<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Option<Vec<ParsedCaptureItemOutcome<'a>>>, CaptureItemParseError> {
    use super::transfer::{TransferNeed, TransferScan};

    if forced_route.is_some()
        || forced_section.is_some()
        || options.explicit_destination
    {
        return Ok(None);
    }
    let scan = super::transfer_destination::scan_transfer_item(
        item,
        options.record_policy,
        options.notebook_policy,
    );
    if matches!(scan, TransferScan::Unclaimed | TransferScan::Escaped { .. }) {
        return Ok(None);
    }
    refuse_transfer_in_list(item)?;
    if let Some(error) = super::transfer_destination::notebook_conflict(
        &scan,
        options.notebook_policy,
        item.start,
    ) {
        return Err(error.into_parse_error());
    }
    match scan {
        TransferScan::Unclaimed | TransferScan::Escaped { .. } => Ok(None),
        TransferScan::Incomplete { need, message, .. } => {
            let code = match need {
                TransferNeed::Destination => "incomplete_transfer",
                TransferNeed::Task => "incomplete_transfer_task",
                TransferNeed::BlockId => "incomplete_transfer_block_id",
                TransferNeed::Drawer => "incomplete_transfer_drawer",
                TransferNeed::Section => "incomplete_transfer_section",
                TransferNeed::Record => "incomplete_transfer_record",
            };
            Err(CaptureItemParseError::coded(code, message))
        }
        TransferScan::Invalid { code, message, .. } => {
            Err(CaptureItemParseError::coded(code, message))
        }
        TransferScan::Refused {
            code,
            message,
            span,
            ..
        } => Err(CaptureItemParseError::coded_at(code, message, Some(span))),
        TransferScan::Valid {
            sources,
            arrow,
            destination,
        } => {
            let route = destination.route.clone();
            let parsed = ParsedCaptureText {
                body: String::new(),
                clip: None,
                route: Some(route),
                kind: CaptureKind::Transfer {
                    sources,
                    arrow,
                    destination,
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
            };
            Ok(Some(vec![parsed_capture_item_outcome(
                item,
                parsed,
                Vec::new(),
                None,
            )]))
        }
    }
}

/// Refuse a transfer-shaped bullet under a lone `@route` list header.
fn refuse_transfer_in_list(
    item: &CaptureItem<'_>,
) -> Result<(), CaptureItemParseError> {
    let Some(list) = item.list.as_ref() else {
        return Ok(());
    };
    let header = list
        .section
        .as_deref()
        .map(|section| format!("@{}#{section}", list.route))
        .unwrap_or_else(|| format!("@{}", list.route));
    let marker = item
        .lines
        .first()
        .map(|line| line.raw.text.trim())
        .unwrap_or_default();
    let suggestion =
        format!("give it its own item (a blank line, then `{marker}`)");
    Err(CaptureItemParseError::coded(
        "list_bullet_marker",
        super::project_tasks::list_bullet_marker_error(
            &header,
            &format!("{}.md", list.route),
            marker,
            &suggestion,
        ),
    ))
}

/// Parse a line whose `\>` escapes its transfer arrow, once no notebook or
/// record has claimed it. The backslash is blanked so offsets hold, and the
/// arrow stays literal text.
fn parse_escaped_transfer<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Option<Vec<ParsedCaptureItemOutcome<'a>>>, CaptureItemParseError> {
    if forced_route.is_some()
        || forced_section.is_some()
        || options.explicit_destination
    {
        return Ok(None);
    }
    let Some(offset) = super::transfer::escape_offset(item) else {
        return Ok(None);
    };
    refuse_transfer_in_list(item)?;
    let mut escaped = item.source.to_string();
    escaped.replace_range(offset..offset + 1, " ");
    let view = capture_item_source_view(item, &escaped);
    let outcomes = parse_capture_item_members_legacy(
        &view,
        &view,
        None,
        forced_route,
        forced_section,
        options,
    )?;
    Ok(Some(
        outcomes
            .into_iter()
            .map(|outcome| {
                rebind_capture_item_declarations(outcome, item.source)
            })
            .collect(),
    ))
}

/// Claim a merge-in directive before target-run fan-out. Returns `None`
/// when the shared scanner leaves the parent line unclaimed (or a forced
/// destination keeps the line literal), so callers continue with ordinary
/// item parsing.
fn parse_merge_claim<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Option<Vec<ParsedCaptureItemOutcome<'a>>>, CaptureItemParseError> {
    if forced_route.is_none()
        && forced_section.is_none()
        && !options.explicit_destination
    {
        let Some(parent) = item.lines.first().map(|line| line.raw) else {
            return Ok(None);
        };
        let scan = super::merge_in::scan_merge_in_line(
            &parent,
            item.source,
            item.lines.len() > 1,
        );
        match scan {
            super::merge_in::MergeInScan::Unclaimed => return Ok(None),
            super::merge_in::MergeInScan::Escaped {
                backslash_span,
                arrow_span,
            } => {
                let mut masked = item.source.as_bytes().to_vec();
                let from = backslash_span.0.min(masked.len());
                let arrow_start = arrow_span.0.min(masked.len());
                // Mask the escape backslash plus the entire tail with spaces
                // so the prefix parses alone; offsets are preserved.
                for byte in masked.iter_mut().skip(from) {
                    *byte = b' ';
                }
                let masked_text = String::from_utf8(masked)
                    .unwrap_or_else(|_| item.source.to_string());
                let view = capture_item_source_view(item, &masked_text);
                let outcomes = parse_capture_item_members_legacy(
                    &view,
                    &view,
                    None,
                    forced_route,
                    forced_section,
                    options,
                )?;
                // Restore the literal tail (`< ...` without the backslash)
                // into the body in place.
                let tail_literal = item
                    .source
                    .get(arrow_start..parent.end)
                    .unwrap_or("")
                    .trim_start()
                    .to_string();
                let mut rebound = Vec::new();
                for outcome in outcomes {
                    let mut parsed = outcome.parsed;
                    if !tail_literal.is_empty() {
                        if parsed.body.trim().is_empty() {
                            parsed.body = tail_literal.clone();
                        } else {
                            parsed.body = format!(
                                "{} {}",
                                parsed.body.trim_end(),
                                tail_literal
                            );
                        }
                    }
                    let mut fresh = rebind_capture_item_declarations(
                        ParsedCaptureItemOutcome {
                            index: outcome.index,
                            start: outcome.start,
                            end: outcome.end,
                            line_start: outcome.line_start,
                            line_end: outcome.line_end,
                            parsed,
                            declarations: outcome.declarations,
                            local_destination_marker: outcome
                                .local_destination_marker,
                            list: outcome.list,
                            fanout: outcome.fanout,
                        },
                        item.source,
                    );
                    // The escaped tail never routes or fans out.
                    fresh.parsed.merge_in = None;
                    rebound.push(fresh);
                }
                return Ok(Some(rebound));
            }
            super::merge_in::MergeInScan::Incomplete { message, .. } => {
                return Err(CaptureItemParseError::coded(
                    super::merge_in::INCOMPLETE_MERGE_IN_CODE,
                    message,
                ));
            }
            super::merge_in::MergeInScan::Invalid { code, message, .. } => {
                return Err(CaptureItemParseError::coded(code, message));
            }
            super::merge_in::MergeInScan::Valid { sources, arrow } => {
                return parse_merge_valid(
                    item,
                    forced_route,
                    forced_section,
                    options,
                    parent,
                    sources,
                    arrow,
                );
            }
        }
    }
    Ok(None)
}

fn masked_source_for_merge(source: &str, from: usize, to: usize) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let end = to.min(bytes.len());
    let start = from.min(end);
    for byte in bytes.iter_mut().skip(start).take(end - start) {
        *byte = b' ';
    }
    String::from_utf8(bytes).unwrap_or_else(|_| source.to_string())
}

fn parse_merge_valid<'a>(
    item: &CaptureItem<'a>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
    parent: RawLine<'_>,
    sources: Vec<super::merge_in::MergeInSource>,
    arrow: super::merge_in::MergeInArrow,
) -> Result<Option<Vec<ParsedCaptureItemOutcome<'a>>>, CaptureItemParseError> {
    // An empty left side names no new task.
    let left_prefix_len = arrow.start.saturating_sub(parent.start);
    if parent
        .text
        .get(..left_prefix_len)
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        return Err(CaptureItemParseError::coded(
            super::merge_in::MERGE_IN_NEEDS_NEW_TASK_CODE,
            merge_needs_new_task_message(&parent, &sources, MergeNeeds::Empty),
        ));
    }
    // Mask the clause bytes (arrow through end of parent line) and parse
    // the left side with the ordinary parser. Scope the masked view so the
    // local borrow ends before the rebound outcome leaves this function.
    let mut outcome = {
        let masked =
            masked_source_for_merge(item.source, arrow.start, parent.end);
        let view = capture_item_source_view(item, &masked);
        let left_outcomes = parse_capture_item_members_legacy(
            &view,
            &view,
            None,
            forced_route,
            forced_section,
            options,
        )?;
        if left_outcomes.len() != 1 {
            return Err(CaptureItemParseError::coded(
                super::merge_in::MERGE_IN_NEEDS_NEW_TASK_CODE,
                merge_needs_new_task_message(
                    &parent,
                    &sources,
                    MergeNeeds::TargetRun,
                ),
            ));
        }
        let outcome = left_outcomes.into_iter().next().expect("one left");
        // Rebind to original offsets before context checks so spans index
        // the exact draft.
        rebind_capture_item_declarations(outcome, item.source)
    };
    if let Some(error) = super::notebook::first_notebook_task_route(
        options.notebook_policy,
        sources.iter().map(|source| {
            (source.route.as_str(), Some((source.start, source.end)))
        }),
        item.start,
    ) {
        return Err(error.into_parse_error());
    }
    if let Some(route) = outcome.parsed.route.as_deref()
        && let Some(error) = super::notebook::notebook_task_route_error(
            options.notebook_policy,
            route,
            None,
            item.start,
        )
    {
        return Err(error.into_parse_error());
    }
    // Lexical `&`/`*`/`~`/`~~` source matches refuse before kind checks.
    if let Some((message, span)) =
        merge_source_also_marked_message(&outcome.parsed, &sources)
    {
        let mut error = CaptureItemParseError::coded(
            super::merge_in::MERGE_IN_SOURCE_ALSO_MARKED_CODE,
            message,
        );
        error.span = Some(span);
        return Err(error);
    }
    let needs = classify_merge_left(&outcome.parsed);
    match needs {
        MergeNeeds::Allowed => {
            let clause = super::model::MergeInClause {
                arrow: (arrow.start, arrow.end),
                sources: sources
                    .into_iter()
                    .map(|source| super::model::MergeInSource {
                        marker: source.marker,
                        route: source.route,
                        block_id: source.block_id,
                        start: source.start,
                        end: source.end,
                    })
                    .collect(),
            };
            outcome.parsed.merge_in = Some(clause);
            Ok(Some(vec![outcome]))
        }
        _ => Err(CaptureItemParseError::coded(
            super::merge_in::MERGE_IN_NEEDS_NEW_TASK_CODE,
            merge_needs_new_task_message(&parent, &sources, needs),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MergeNeeds {
    Allowed,
    Empty,
    StartClose,
    Project,
    Existing,
    NoTask,
    TargetRun,
}

fn classify_merge_left(parsed: &ParsedCaptureText) -> MergeNeeds {
    // `parsed` comes from the masked view (the clause is blanked), so an
    // empty body with no route, clip, or markers means nothing precedes `<`.
    let is_empty = parsed.body.trim().is_empty()
        && parsed.route.is_none()
        && parsed.clip.is_none()
        && parsed.sub_bullets.is_empty()
        && parsed.dependencies.is_empty()
        && parsed.blocked_tasks.is_empty()
        && parsed.relations.is_empty()
        && parsed.type_marker.is_none()
        && matches!(
            parsed.kind,
            CaptureKind::Task | CaptureKind::Bullet { .. }
        );
    if is_empty {
        return MergeNeeds::Empty;
    }
    match &parsed.kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {
            MergeNeeds::Allowed
        }
        CaptureKind::Pomodoro { start, close, .. } => {
            if start.is_none() && close.is_none() {
                MergeNeeds::Allowed
            } else {
                MergeNeeds::StartClose
            }
        }
        CaptureKind::ProjectNote { .. } => MergeNeeds::Project,
        CaptureKind::PomodoroLink { .. }
        | CaptureKind::TaskToggle { .. }
        | CaptureKind::TaskTag { .. }
        | CaptureKind::TaskSaseBlock { .. }
        | CaptureKind::TaskComplete { .. }
        | CaptureKind::SubBullet { .. } => MergeNeeds::Existing,
        CaptureKind::Transfer { .. } => MergeNeeds::Existing,
        CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. }
        | CaptureKind::PomodoroClose { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroStart { .. } => MergeNeeds::NoTask,
        CaptureKind::Ref(_)
        | CaptureKind::Bullet { .. }
        | CaptureKind::PomodoroNote
        | CaptureKind::RecordNote { .. }
        | CaptureKind::RecordUpdate { .. }
        | CaptureKind::NotePull { .. }
        | CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. } => MergeNeeds::NoTask,
    }
}

fn merge_needs_new_task_message(
    parent: &RawLine<'_>,
    sources: &[super::merge_in::MergeInSource],
    needs: MergeNeeds,
) -> String {
    const PREFIX: &str = "< merges into the task this line creates";
    match needs {
        MergeNeeds::Empty => {
            format!("{PREFIX}; name the new task before <")
        }
        MergeNeeds::StartClose => {
            format!(
                "{PREFIX}; the new task must stay open to take in other tasks; start or close it in a later item"
            )
        }
        MergeNeeds::Project => {
            format!(
                "{PREFIX}; a new project keeps tasks as tasks: list them as - ^id bullets to move them in"
            )
        }
        MergeNeeds::Existing | MergeNeeds::TargetRun => {
            // Offer `Use >` only for the one-destination-token left side.
            let left = parent_left_trimmed(parent);
            if super::transfer::is_single_destination_token(&left) {
                let sources_text = sources
                    .iter()
                    .map(|source| source.marker.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{PREFIX}; {left} already exists. Write {sources_text} > {left}")
            } else {
                format!("{PREFIX}; this line names an existing task")
            }
        }
        MergeNeeds::NoTask => {
            format!("{PREFIX}; this line creates no task")
        }
        MergeNeeds::Allowed => unreachable!(),
    }
}

fn parent_left_trimmed(parent: &RawLine<'_>) -> String {
    // Left side up to the first `<` claim position; the scanner already
    // validated it, so split at the first standalone `<`.
    let mut left_end = parent.text.len();
    for (index, _) in parent.text.char_indices() {
        if parent.text[index..].starts_with('<') {
            // Check standalone: whitespace or start before, whitespace or
            // end after (or claimable following handles the rest).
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
    parent.text[..left_end].trim().to_string()
}

fn merge_source_also_marked_message(
    parsed: &ParsedCaptureText,
    sources: &[super::merge_in::MergeInSource],
) -> Option<(String, (usize, usize))> {
    let mut targets: Vec<(
        String,
        String,
        &'static str,
        Option<(usize, usize)>,
    )> = Vec::new();
    for dependency in &parsed.dependencies {
        targets.push((
            dependency.note.to_ascii_lowercase(),
            dependency.block_id.clone(),
            "prerequisite",
            dependency.span,
        ));
    }
    for blocked in &parsed.blocked_tasks {
        targets.push((
            blocked.note.to_ascii_lowercase(),
            blocked.block_id.clone(),
            "dependent",
            blocked.span,
        ));
    }
    for relation in &parsed.relations {
        let role = match relation.direction {
            super::editor_model::RelationDirection::To => "relation",
            super::editor_model::RelationDirection::From => "relation",
        };
        targets.push((
            relation.note.to_ascii_lowercase(),
            relation.block_id.clone(),
            role,
            relation.span,
        ));
    }
    for source in sources {
        let route = source.route.to_ascii_lowercase();
        if let Some((_, _, _, span)) =
            targets.iter().find(|(note, block_id, _, _)| {
                *note == route && *block_id == source.block_id
            })
        {
            return Some((
                "that source merges into the new task; it can't also be its prerequisite/dependent/relation"
                    .to_string(),
                span.unwrap_or((source.start, source.end)),
            ));
        }
    }
    None
}

fn parse_capture_item_members_legacy<'a>(
    original_item: &CaptureItem<'a>,
    item: &CaptureItem<'_>,
    sase_pre: Option<&super::sase_block::SasePreScan>,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<Vec<ParsedCaptureItemOutcome<'a>>, CaptureItemParseError> {
    let Some(run) = select_target_run_for_item(
        item,
        forced_route,
        forced_section,
        options.priority_level_count,
    )?
    else {
        let parsed = parse_capture_item_with_sase(
            original_item,
            item,
            sase_pre,
            forced_route,
            forced_section,
            options,
            None,
        )?;
        return Ok(vec![rebind_capture_item_declarations(
            parsed,
            original_item.source,
        )]);
    };
    let count = run.selection.members.len();
    let mut outcomes = Vec::with_capacity(count);
    for (member_index, member) in run.selection.members.iter().enumerate() {
        let masked_source =
            super::target_runs::masked_source_for_member_with_terminals(
                item.source,
                &run.selection.members,
                member_index,
                &run.terminal_spans,
            );
        let view = capture_item_source_view(item, &masked_source);
        let parsed = parse_capture_item_with_sase(
            original_item,
            &view,
            sase_pre,
            forced_route,
            forced_section,
            options,
            Some(&run),
        )?;
        let mut outcome =
            rebind_capture_item_declarations(parsed, original_item.source);
        outcome.fanout = Some(FanoutContext {
            line: run.line,
            position: member_index + 1,
            count,
            marker: member.marker_text.clone(),
        });
        outcomes.push(outcome);
    }
    if count > 1
        && outcomes.iter().any(|outcome| {
            !outcome.parsed.sase_block.is_no_edit()
                && matches!(
                    outcome.parsed.kind,
                    CaptureKind::TaskSaseBlock { .. }
                        | CaptureKind::SubBullet { .. }
                        | CaptureKind::TaskTag { .. }
                        | CaptureKind::TaskToggle { .. }
                )
        })
    {
        return Err(CaptureItemParseError::coded(
            super::sase_block::UNSUPPORTED_SASE_BLOCK_CODE,
            super::sase_block::multi_target_sase_error(),
        ));
    }
    Ok(outcomes)
}

fn capture_item_source_view<'a>(
    item: &CaptureItem<'_>,
    source: &'a str,
) -> CaptureItem<'a> {
    let lines = item
        .lines
        .iter()
        .map(|line| ItemLine {
            raw: RawLine {
                text: &source[line.raw.start..line.raw.end],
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

fn rebind_capture_item_declarations<'a>(
    outcome: ParsedCaptureItemOutcome<'_>,
    source: &'a str,
) -> ParsedCaptureItemOutcome<'a> {
    let declarations = outcome
        .declarations
        .into_iter()
        .map(|declaration| {
            let start = declaration.token.start;
            let end = declaration.token.end;
            GlobalDeclarationToken {
                token: Token {
                    text: source.get(start..end).unwrap_or(""),
                    start,
                    end,
                },
                line_number: declaration.line_number,
            }
        })
        .collect();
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

/// Refuse two equal task IDs inside one capture list. Ordinary items keep
/// their plan-time duplicate handling against staged content; list bullets
/// fail up front so one bad bullet cannot depend on parse order.
fn check_list_duplicate_ids(
    outcomes: &[ParsedCaptureItemOutcome<'_>],
) -> Result<(), CaptureItemParseError> {
    let mut seen: Vec<(usize, usize, String, usize, usize)> = Vec::new();
    for outcome in outcomes {
        let Some(list) = outcome
            .list
            .as_ref()
            .filter(|list| !list.ownerless && list.kind == ListKind::Tasks)
        else {
            continue;
        };
        let block_id = match &outcome.parsed.kind {
            CaptureKind::Pomodoro { block_id, .. } => Some(block_id),
            CaptureKind::TaskWithBlockId { block_id } => Some(block_id),
            _ => None,
        };
        let Some(block_id) = block_id else {
            continue;
        };
        if let Some((_, _, _, first_line, _)) = seen.iter().find(|seen| {
            seen.0 == list.header_start
                && seen.1 == list.header_end
                && seen.2.eq_ignore_ascii_case(block_id)
        }) {
            let first_line = *first_line;
            return Err(CaptureItemParseError::coded(
                "duplicate_project_task_id",
                format!(
                    "capture item {} starting on line {}: {}",
                    outcome.index + 1,
                    outcome.line_start,
                    super::project_tasks::duplicate_project_task_id_error(
                        block_id,
                        first_line,
                        outcome.line_start,
                    )
                ),
            ));
        }
        seen.push((
            list.header_start,
            list.header_end,
            block_id.clone(),
            outcome.line_start,
            outcome.index,
        ));
    }
    Ok(())
}

fn parse_template_expansion(
    expansion: super::template::TemplateExpansion,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Result<ParsedCaptureDraft, TemplateCodedError> {
    let instance_options = template_instance_options(options);
    let mut items = Vec::with_capacity(expansion.instances.len());

    for instance in &expansion.instances {
        let parsed_items = parse_single_template_instance(
            instance,
            forced_route,
            forced_section,
            &instance_options,
        )?;
        for (outcome_parsed, ref_source, fanout) in parsed_items {
            items.push(ParsedCaptureItem {
                index: instance.row - 1,
                start: instance.row_range.start,
                end: instance.row_range.end,
                line_start: instance.line,
                line_end: instance.line,
                parsed: outcome_parsed,
                list: None,
                ref_source,
                template_row: Some(TemplateRowSummary {
                    row: instance.row,
                    line: instance.line,
                }),
                fanout,
            });
        }
    }

    Ok(ParsedCaptureDraft {
        global: None,
        items,
        warnings: Vec::new(),
        template: Some(expansion.summary),
        expanded_text: Some(expansion.text),
    })
}

fn template_instance_options<'a>(
    options: &CaptureParseOptions<'a>,
) -> CaptureParseOptions<'a> {
    CaptureParseOptions {
        has_global_destination: false,
        ..*options
    }
}

fn parse_single_template_instance(
    instance: &super::template::TemplateInstance,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    instance_options: &CaptureParseOptions<'_>,
) -> Result<
    Vec<(
        ParsedCaptureText,
        Option<RefParentSource>,
        Option<FanoutContext>,
    )>,
    TemplateCodedError,
> {
    let instance_draft;
    let draft_items = if instance_options.sase_blocks {
        instance_draft = split_capture_draft_inner(&instance.text, false, true);
        let mut shifted_items = instance_draft.items;
        let offset = instance.template_line_start.saturating_sub(1);
        for item in &mut shifted_items {
            item.line_start += offset;
            item.line_end += offset;
            for line in &mut item.lines {
                line.line_number += offset;
            }
            for fence in &mut item.sase_fences {
                fence.open_line_index += offset;
                if let Some(close) = &mut fence.close_line_index {
                    *close += offset;
                }
                fence.end_line_index += offset;
            }
            for recipe in &mut item.sase_recipe_lines {
                recipe.line_index += offset;
            }
        }
        shifted_items
    } else {
        let lines = split_physical_lines(&instance.text)
            .into_iter()
            .enumerate()
            .map(|(index, raw)| ItemLine {
                raw,
                line_number: instance.template_line_start + index,
            })
            .collect::<Vec<_>>();
        // Template rows are never split by headers.
        split_items_from_item_lines(&lines, &instance.text, false)
    };
    if instance_options.recognize_lists
        && !instance_options.explicit_destination
        && forced_route.is_none()
        && forced_section.is_none()
        && let Some(scopes) = instance_options.route_scopes
    {
        for item in &draft_items {
            if let Some(scope) = route_scope_tokens_for_item_with_sase(
                item,
                scopes,
                instance_options.sase_blocks,
            )
            .first()
            {
                let mut error = route_scope_refusal(scope);
                error.item = Some(instance.row);
                return Err(error.into());
            }
        }
    }
    if draft_items
        .first()
        .and_then(|item| item.lines.first())
        .and_then(|line| detect_list_header(&line.raw))
        .is_some()
    {
        return Err(TemplateCodedError::coded(
            "template_list",
            template_row_error(
                instance.row,
                instance.line,
                template_list_error(),
            ),
        ));
    }
    if draft_items.len() != 1 {
        return Err(TemplateCodedError::coded(
            "template_session_operator",
            template_session_error(instance.row, instance.line),
        ));
    }
    let outcomes = parse_capture_item_members(
        &draft_items[0],
        forced_route,
        forced_section,
        instance_options,
    )
    .map_err(|error| TemplateCodedError {
        code: error.code,
        message: template_row_error(instance.row, instance.line, error.message),
        // Expanded template bytes do not map to a contiguous range in the
        // user's template draft.
        item: None,
        span: None,
    })?;
    let mut parsed_items = Vec::with_capacity(outcomes.len());
    for mut outcome in outcomes {
        if outcome.parsed.has_clip_site() {
            return Err(TemplateCodedError::coded(
                "template_clipboard",
                template_clipboard_error(instance.row, instance.line),
            ));
        }
        if is_template_session_kind(&outcome.parsed.kind) {
            return Err(TemplateCodedError::coded(
                "template_session_operator",
                template_session_error(instance.row, instance.line),
            ));
        }
        finish_item_dependency_target(&mut outcome.parsed, false).map_err(
            |message| {
                TemplateCodedError::generic(template_row_error(
                    instance.row,
                    instance.line,
                    message,
                ))
            },
        )?;
        super::row_ids::settle_execution_rows(&mut outcome.parsed, false)
            .map_err(|message| {
                TemplateCodedError::coded(
                    "invalid_project_task_id",
                    template_row_error(instance.row, instance.line, message),
                )
            })?;

        let ref_source = if matches!(outcome.parsed.kind, CaptureKind::Ref(_)) {
            if forced_route.is_some()
                || outcome.local_destination_marker.is_some()
            {
                Some(RefParentSource::Explicit)
            } else if outcome.parsed.route.is_some() {
                Some(RefParentSource::Global)
            } else {
                Some(RefParentSource::Default)
            }
        } else {
            None
        };
        let fanout = outcome.fanout.map(|mut fanout| {
            // A template item is one authored source row regardless of
            // where its expanded marker landed.
            fanout.line = instance.line;
            fanout
        });
        parsed_items.push((outcome.parsed, ref_source, fanout));
    }
    Ok(parsed_items)
}

fn first_leading_execution_error(
    raw_text: &str,
    analysis: &super::template::TemplateAnalysis,
    upto_row: usize,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &CaptureParseOptions<'_>,
) -> Option<TemplateCodedError> {
    let instance_options = template_instance_options(options);
    for instance in
        super::template::leading_instances(raw_text, analysis, upto_row)
    {
        if let Err(error) = parse_single_template_instance(
            &instance,
            forced_route,
            forced_section,
            &instance_options,
        ) {
            return Some(error);
        }
    }
    None
}

fn template_row_error(row: usize, line: usize, message: String) -> String {
    format!("template row {row} (line {line}): {message}")
}

fn template_clipboard_error(row: usize, line: usize) -> String {
    template_row_error(row, line, super::clip_placement::template_clip_error())
}

fn template_session_error(row: usize, line: usize) -> String {
    template_row_error(
        row,
        line,
        "a template can't drive the Pomodoro session; capture `=`, `x`, `+N`, and `++N` on their own"
            .to_string(),
    )
}

/// A list header has no meaning in a `%t` template: the body is a
/// definition and rows are never split by headers.
pub(crate) fn template_list_error() -> String {
    "a list header cannot appear in a %t template body; capture the list outside the template"
        .to_string()
}

fn is_template_session_kind(kind: &CaptureKind) -> bool {
    match kind {
        CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. }
        | CaptureKind::PomodoroStart { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroClose { .. } => true,
        CaptureKind::Pomodoro { start, close, .. }
        | CaptureKind::PomodoroLink { start, close, .. } => {
            start.is_some() || close.is_some()
        }
        _ => false,
    }
}

pub(super) fn peek_editor_global_route_with_sase(
    draft: &CaptureDraft<'_>,
    sase_blocks: bool,
) -> Option<String> {
    peek_draft_global_with_sase(draft, sase_blocks)
        .ok()
        .flatten()
        .map(|global| global.route)
}

fn peek_draft_global_with_sase<'a>(
    draft: &CaptureDraft<'a>,
    sase_blocks: bool,
) -> Result<Option<ParsedGlobalDestination>, CaptureItemParseError> {
    let mut declarations = draft.declarations.clone();
    let mut seen = std::collections::HashSet::new();
    for declaration in &declarations {
        seen.insert((declaration.token.start, declaration.token.end));
    }
    for item in &draft.items {
        for line in &item.lines {
            let line_view = if sase_blocks
                && let Some(tail) = super::directive::scan_sase_tail_in_line(
                    line.raw.text,
                    line.raw.start,
                ) {
                let prefix_len = tail.delimiter_start - line.raw.start;
                RawLine {
                    text: &line.raw.text[..prefix_len],
                    start: line.raw.start,
                    end: tail.delimiter_start,
                }
            } else {
                line.raw
            };
            for token in tokenize_line_with_spans(&line_view) {
                if token.text.starts_with("@@")
                    && seen.insert((token.start, token.end))
                {
                    declarations.push(GlobalDeclarationToken {
                        token,
                        line_number: line.line_number,
                    });
                }
            }
        }
    }
    resolve_global_declaration_strict(&declarations).map_err(Into::into)
}

pub(super) fn resolve_global_declaration_strict(
    declarations: &[GlobalDeclarationToken<'_>],
) -> Result<Option<ParsedGlobalDestination>, String> {
    let Some(first) = declarations.first() else {
        return Ok(None);
    };
    if let Some(second) = declarations.get(1) {
        return Err(duplicate_global_destination_error(
            first.line_number,
            second.line_number,
        ));
    }
    parse_global_destination_token(
        first.token.text,
        first.token.start,
        first.token.end,
        first.line_number,
    )
    .map(Some)
}

pub(super) fn duplicate_global_destination_error(
    first_line: usize,
    second_line: usize,
) -> String {
    format!(
        "duplicate global destination declaration on line {second_line}; first declaration is on line {first_line}"
    )
}

pub(super) fn capture_shadow_warnings(
    item_outcomes: &[ParsedCaptureItemOutcome<'_>],
) -> Vec<String> {
    let mut warnings = Vec::new();
    for outcome in item_outcomes {
        let Some(local_marker) = outcome.local_destination_marker.as_deref()
        else {
            continue;
        };
        for declaration in &outcome.declarations {
            warnings.push(global_destination_shadowed_warning(
                local_marker,
                declaration.token.text,
            ));
        }
    }
    warnings
}

pub(super) fn global_destination_shadowed_warning(
    local_marker: &str,
    declaration: &str,
) -> String {
    format!(
        "this item's {local_marker} marker overrides the {declaration} destination it declares; move {declaration} to an item without a local marker, or delete {local_marker}"
    )
}

pub(super) fn parse_global_destination_token(
    token: &str,
    start: usize,
    end: usize,
    line: usize,
) -> Result<ParsedGlobalDestination, String> {
    let rest = token
        .strip_prefix("@@")
        .ok_or_else(|| GLOBAL_DESTINATION_SHAPE_ERROR.to_string())?;
    if rest.contains('+')
        || rest.contains('#')
        || rest.contains('^')
        || rest.contains(':')
    {
        return Err(invalid_global_destination_place_error(token));
    }
    if rest.ends_with('!') {
        return Err(EXPLICIT_TOGGLE_GLOBAL_ERROR.to_string());
    }
    if rest.is_empty() {
        return Err(GLOBAL_DESTINATION_SHAPE_ERROR.to_string());
    }
    if !is_route_token(rest) {
        return Err(GLOBAL_DESTINATION_ROUTE_ERROR.to_string());
    }
    Ok(ParsedGlobalDestination {
        start,
        end,
        line,
        route: rest.to_ascii_lowercase(),
    })
}

pub(super) fn inherit_global_destination(
    parsed: &mut ParsedCaptureText,
    global: &ParsedGlobalDestination,
) {
    if parsed.route.is_some() || !matches!(parsed.kind, CaptureKind::Task) {
        return;
    }
    parsed.route = Some(global.route.clone());
}

pub(super) fn global_declarations_from_tokens<'a>(
    tokens: Vec<Token<'a>>,
    line_number: usize,
) -> Vec<GlobalDeclarationToken<'a>> {
    tokens
        .into_iter()
        .map(|token| GlobalDeclarationToken { token, line_number })
        .collect()
}

/// Remove every `@@...` token from `tokens`, returning them in source order.
pub(super) fn take_global_declarations<T: ParseToken>(
    tokens: &mut Vec<T>,
) -> Vec<T> {
    let mut declarations = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index].text().starts_with("@@") {
            declarations.push(tokens.remove(index));
        } else {
            index += 1;
        }
    }
    declarations
}
