//! `+stem` record-ref lexer and snapshot resolution.
//!
//! The scanner is pure and policy-free: it never reads the vault. Capture,
//! completion, and rewrite all reuse the same token stream. Resolution
//! consumes one album [`FolderIndex`] snapshot per transaction.

use super::editor_model::{
    Diagnostic, DiagnosticRewrite, Severity, Span, SpanKind,
};
use super::record::{
    is_addressable_update_stem, RecordAction, RecordClaim, RecordNoteIntent,
    RecordNoteLine,
};
use crate::native::albums::index::alias_text;
use crate::native::capture_links::is_protected_markup_range;
use crate::native::records::catalog::{FolderIndex, StemLookup};

pub(crate) const RECORD_REF_UNKNOWN_CODE: &str = "record_ref_unknown";
pub(crate) const RECORD_REF_SELF_CODE: &str = "record_ref_self";
pub(crate) const RECORD_REF_AMBIGUOUS_CODE: &str = "record_ref_ambiguous";
pub(crate) const RECORD_REF_IN_TITLE_CODE: &str = "record_ref_in_title";
pub(crate) const RECORD_REF_UNSUPPORTED_CODE: &str = "record_ref_unsupported";
pub(crate) const RECORD_REF_CROSS_ALBUM_CODE: &str = "record_ref_cross_album";

/// Where a scanned region sits on a claimed record item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordRefPlacement {
    NoteText,
    CreateTitle,
}

/// One scan region: title or note-line text plus its absolute source base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordRefRegion {
    pub(crate) text: String,
    pub(crate) base: usize,
    pub(crate) placement: RecordRefPlacement,
}

/// Lexer classification of one `+` token. Resolution never invents a
/// class the scanner did not claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecordRefLexKind {
    /// `+stem` in record note text.
    Ref,
    /// `+stem` in a create title.
    InTitle,
    /// `+beta.v2` and other glued continuations.
    UnsupportedContinuation,
    /// `+album/stem`. The spelling stays reserved.
    CrossAlbum { album: String, tail: String },
}

/// One claimed `+` token with absolute UTF-8 source ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordRefToken {
    pub(crate) range: (usize, usize),
    pub(crate) stem_range: (usize, usize),
    pub(crate) stem: String,
    pub(crate) raw: String,
    pub(crate) kind: RecordRefLexKind,
}

/// Wire `state` values for a `record_ref` span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordRefState {
    Resolved,
    Unknown,
    SelfRef,
    Ambiguous,
    InTitle,
    Unsupported,
    CrossAlbum,
}

impl RecordRefState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Resolved => "resolved",
            Self::Unknown => "unknown",
            Self::SelfRef => "self",
            Self::Ambiguous => "ambiguous",
            Self::InTitle => "in_title",
            Self::Unsupported => "unsupported",
            Self::CrossAlbum => "cross_album",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        match code {
            RECORD_REF_UNKNOWN_CODE => Some(Self::Unknown),
            RECORD_REF_SELF_CODE => Some(Self::SelfRef),
            RECORD_REF_AMBIGUOUS_CODE => Some(Self::Ambiguous),
            RECORD_REF_IN_TITLE_CODE => Some(Self::InTitle),
            RECORD_REF_UNSUPPORTED_CODE => Some(Self::Unsupported),
            RECORD_REF_CROSS_ALBUM_CODE => Some(Self::CrossAlbum),
            _ => None,
        }
    }
}

/// Snapshot resolution of one lexer token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordRefHit {
    pub(crate) token: RecordRefToken,
    pub(crate) state: RecordRefState,
    pub(crate) stem: String,
    pub(crate) path: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) suggestions: Vec<String>,
}

impl RecordRefHit {
    pub(crate) fn is_resolved(&self) -> bool {
        self.state == RecordRefState::Resolved
    }

    pub(crate) fn link(&self) -> Option<RecordRefLink> {
        Some(RecordRefLink {
            stem: self.stem.clone(),
            path: self.path.clone()?,
            title: self.title.clone()?,
            span: self.wire_span(),
        })
    }

    pub(crate) fn wire_span(&self) -> RecordRefSpan {
        RecordRefSpan {
            start: self.token.range.0,
            end: self.token.range.1,
        }
    }
}

/// One expanded same-album link for parse / dry-run / commit JSON.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RecordRefLink {
    pub(crate) stem: String,
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) span: RecordRefSpan,
}

/// Wire `{ start, end }` for a record-ref token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RecordRefSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Scan record note-text and create-title regions for `+stem` tokens.
pub(crate) fn scan_record_refs(
    source: &str,
    regions: &[RecordRefRegion],
) -> Vec<RecordRefToken> {
    let mut tokens = Vec::new();
    for region in regions {
        tokens.extend(scan_region(source, region));
    }
    tokens.sort_by_key(|token| token.range.0);
    tokens
}

/// Title plus every note line, including nested lines. Field values and
/// bold section headers stay out: they are not record note text.
pub(crate) fn regions_for_intent(
    intent: &RecordNoteIntent,
) -> Vec<RecordRefRegion> {
    let mut regions = Vec::new();
    if let Some(range) = intent.title_range {
        let placement = match intent.action {
            RecordAction::Create => RecordRefPlacement::CreateTitle,
            RecordAction::Update => RecordRefPlacement::NoteText,
        };
        regions.push(RecordRefRegion {
            text: intent.title.clone(),
            base: range.0,
            placement,
        });
    }
    for group in &intent.notes {
        for line in &group.lines {
            push_note_line_regions(line, &mut regions);
        }
    }
    regions
}

fn push_note_line_regions(
    line: &RecordNoteLine,
    regions: &mut Vec<RecordRefRegion>,
) {
    regions.push(RecordRefRegion {
        text: line.text.clone(),
        base: line.range.0,
        placement: RecordRefPlacement::NoteText,
    });
    for child in &line.children {
        push_note_line_regions(child, regions);
    }
}

/// First lexer-level refusal (in-title, unsupported, cross-album). Catalog
/// states (unknown / self / ambiguous) resolve later against a snapshot.
pub(crate) fn first_lexer_refusal(
    source: &str,
    intent: &RecordNoteIntent,
) -> Option<RecordClaim> {
    let tokens = scan_record_refs(source, &regions_for_intent(intent));
    tokens
        .into_iter()
        .find_map(|token| token_refusal(source, &token))
}

pub(crate) fn record_ref_spans(
    source: &str,
    intent: &RecordNoteIntent,
) -> Vec<Span> {
    scan_record_refs(source, &regions_for_intent(intent))
        .into_iter()
        .map(|token| Span {
            start: token.range.0,
            end: token.range.1,
            kind: SpanKind::RecordRef,
            project_note: None,
            title: None,
            key: Some(token.stem),
            section_action: None,
        })
        .collect()
}

pub(crate) fn token_diagnostic(
    _source: &str,
    token: &RecordRefToken,
) -> Option<Diagnostic> {
    let (code, message, rewrite) = match &token.kind {
        RecordRefLexKind::Ref => return None,
        RecordRefLexKind::InTitle => (
            RECORD_REF_IN_TITLE_CODE,
            format!(
                "`{}` links a record; put the link on a bullet, not the title",
                token.raw
            ),
            keep_as_text_rewrite(token),
        ),
        RecordRefLexKind::UnsupportedContinuation => (
            RECORD_REF_UNSUPPORTED_CODE,
            format!(
                "`{}` is not a record ref — write `{}` to keep it as text, or `[[{}` for a wikilink",
                token.raw,
                escaped_plus(&token.raw),
                token.raw.trim_start_matches('+'),
            ),
            keep_as_text_rewrite(token),
        ),
        RecordRefLexKind::CrossAlbum { album, tail } => (
            RECORD_REF_CROSS_ALBUM_CODE,
            format!(
                "`{}` cannot link across albums; write `[[{album}/{tail}` or `{}` to keep it as text",
                token.raw,
                escaped_plus(&token.raw),
            ),
            keep_as_text_rewrite(token),
        ),
    };
    Some(Diagnostic {
        severity: Severity::Error,
        code,
        message,
        range: Some(token.range),
        rewrite: Some(rewrite),
    })
}

/// Span plus Keep-as-text rewrite for a grammar-level record-ref refusal.
pub(crate) fn refusal_editor_bits(
    source: &str,
    span: Option<(usize, usize)>,
) -> (Vec<Span>, Option<DiagnosticRewrite>) {
    let Some((start, end)) = span else {
        return (Vec::new(), None);
    };
    let raw = source.get(start..end).unwrap_or("+");
    let stem = raw.strip_prefix('+').unwrap_or(raw);
    let stem = stem
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '-'))
        .next()
        .unwrap_or(stem);
    (
        vec![Span {
            start,
            end,
            kind: SpanKind::RecordRef,
            project_note: None,
            title: None,
            key: Some(stem.to_string()),
            section_action: None,
        }],
        Some(DiagnosticRewrite {
            start,
            end,
            replacement: escaped_plus(raw),
            label: "Keep as text".to_owned(),
        }),
    )
}

fn token_refusal(source: &str, token: &RecordRefToken) -> Option<RecordClaim> {
    let diagnostic = token_diagnostic(source, token)?;
    Some(RecordClaim::Refused {
        code: diagnostic.code,
        message: diagnostic.message,
        span: diagnostic.range,
    })
}

fn keep_as_text_rewrite(token: &RecordRefToken) -> DiagnosticRewrite {
    DiagnosticRewrite {
        start: token.range.0,
        end: token.range.1,
        replacement: escaped_plus(&token.raw),
        label: "Keep as text".to_owned(),
    }
}

fn escaped_plus(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix('+') {
        format!("\\+{rest}")
    } else {
        format!("\\{raw}")
    }
}

/// Resolve one snapshot of tokens against one album folder.
pub(crate) fn resolve_tokens(
    tokens: &[RecordRefToken],
    folder: &FolderIndex,
    current_stem: Option<&str>,
) -> Vec<RecordRefHit> {
    tokens
        .iter()
        .map(|token| resolve_token(token, folder, current_stem))
        .collect()
}

pub(crate) fn resolve_token(
    token: &RecordRefToken,
    folder: &FolderIndex,
    current_stem: Option<&str>,
) -> RecordRefHit {
    match &token.kind {
        RecordRefLexKind::InTitle => {
            return hit(
                token,
                RecordRefState::InTitle,
                token.stem.clone(),
                None,
                None,
                Vec::new(),
            );
        }
        RecordRefLexKind::UnsupportedContinuation => {
            return hit(
                token,
                RecordRefState::Unsupported,
                token.stem.clone(),
                None,
                None,
                Vec::new(),
            );
        }
        RecordRefLexKind::CrossAlbum { .. } => {
            return hit(
                token,
                RecordRefState::CrossAlbum,
                token.stem.clone(),
                None,
                None,
                Vec::new(),
            );
        }
        RecordRefLexKind::Ref => {}
    }
    if !is_addressable_update_stem(&token.stem) {
        return hit(
            token,
            RecordRefState::Unknown,
            token.stem.clone(),
            None,
            None,
            suggestions(folder, &token.stem),
        );
    }
    if current_stem.is_some_and(|stem| fold_eq(stem, &token.stem)) {
        return hit(
            token,
            RecordRefState::SelfRef,
            token.stem.clone(),
            None,
            None,
            Vec::new(),
        );
    }
    match folder.lookup_stem(&token.stem) {
        StemLookup::Exact(note) => {
            if current_stem.is_some_and(|stem| fold_eq(stem, &note.stem)) {
                return hit(
                    token,
                    RecordRefState::SelfRef,
                    note.stem.clone(),
                    None,
                    None,
                    Vec::new(),
                );
            }
            let path = note.relative_path.to_string_lossy().replace('\\', "/");
            hit(
                token,
                RecordRefState::Resolved,
                note.stem.clone(),
                Some(path),
                Some(note.display.clone()),
                Vec::new(),
            )
        }
        StemLookup::Ambiguous(notes) => hit(
            token,
            RecordRefState::Ambiguous,
            token.stem.clone(),
            None,
            None,
            notes.iter().map(|note| note.stem.clone()).collect(),
        ),
        StemLookup::None => hit(
            token,
            RecordRefState::Unknown,
            token.stem.clone(),
            None,
            None,
            suggestions(folder, &token.stem),
        ),
    }
}

fn hit(
    token: &RecordRefToken,
    state: RecordRefState,
    stem: String,
    path: Option<String>,
    title: Option<String>,
    suggestions: Vec<String>,
) -> RecordRefHit {
    RecordRefHit {
        token: token.clone(),
        state,
        stem,
        path,
        title,
        suggestions,
    }
}

fn suggestions(folder: &FolderIndex, stem: &str) -> Vec<String> {
    let mut names = Vec::new();
    for note in folder.nearest_stems(stem) {
        push_unique(&mut names, note.stem.clone());
    }
    let folded = fold_key(stem);
    if !folded.is_empty() {
        for note in folder.notes() {
            if names.len() >= 3 {
                break;
            }
            let title = note.title.as_deref().unwrap_or(note.display.as_str());
            if fold_key(title).contains(&folded) {
                push_unique(&mut names, note.stem.clone());
            }
        }
    }
    names.truncate(3);
    names
}

fn push_unique(names: &mut Vec<String>, name: String) {
    if names.iter().any(|existing| fold_eq(existing, &name)) {
        return;
    }
    names.push(name);
}

fn fold_key(value: &str) -> String {
    value.to_lowercase()
}

fn fold_eq(left: &str, right: &str) -> bool {
    fold_key(left) == fold_key(right)
}

/// First catalog-level refusal, with teaching copy and a Keep-as-text rewrite.
pub(crate) fn first_resolution_refusal(
    hits: &[RecordRefHit],
) -> Option<Diagnostic> {
    hits.iter().find_map(hit_diagnostic)
}

pub(crate) fn hit_diagnostic(hit: &RecordRefHit) -> Option<Diagnostic> {
    let token = &hit.token;
    let rewrite = keep_as_text_rewrite(token);
    let (code, message) = match hit.state {
        RecordRefState::Resolved => return None,
        RecordRefState::InTitle => {
            return token_diagnostic("", token);
        }
        RecordRefState::Unsupported => {
            return token_diagnostic("", token);
        }
        RecordRefState::CrossAlbum => {
            return token_diagnostic("", token);
        }
        RecordRefState::Unknown => {
            let mut message = format!("no record `{}` in this album", token.stem);
            if !hit.suggestions.is_empty() {
                message.push_str("; did you mean ");
                message.push_str(
                    &hit.suggestions
                        .iter()
                        .map(|stem| format!("`+{stem}`"))
                        .collect::<Vec<_>>()
                        .join(" or "),
                );
                message.push('?');
            }
            message.push_str(&format!(
                " Write `{}` to keep it as text",
                escaped_plus(&token.raw)
            ));
            (RECORD_REF_UNKNOWN_CODE, message)
        }
        RecordRefState::SelfRef => (
            RECORD_REF_SELF_CODE,
            format!(
                "`{}` links this record to itself; drop it or write `{}` to keep it as text",
                token.raw,
                escaped_plus(&token.raw)
            ),
        ),
        RecordRefState::Ambiguous => {
            let listed = if hit.suggestions.is_empty() {
                token.stem.clone()
            } else {
                hit.suggestions.join(", ")
            };
            (
                RECORD_REF_AMBIGUOUS_CODE,
                format!(
                    "`{}` matches more than one record ({listed}); write `{}` to keep it as text",
                    token.raw,
                    escaped_plus(&token.raw)
                ),
            )
        }
    };
    Some(Diagnostic {
        severity: Severity::Error,
        code,
        message,
        range: Some(token.range),
        rewrite: Some(rewrite),
    })
}

/// Expand resolved `+stem` tokens in note text into titled wikilinks.
/// Unresolved tokens are left untouched; callers refuse those first.
pub(crate) fn expand_text(
    text: &str,
    hits: &[RecordRefHit],
    base: usize,
) -> String {
    let mut replacements = hits
        .iter()
        .filter(|hit| hit.is_resolved())
        .filter_map(|hit| {
            let start = hit.token.range.0.checked_sub(base)?;
            let end = hit.token.range.1.checked_sub(base)?;
            if end > text.len() || start > end {
                return None;
            }
            let path = hit.path.as_deref()?;
            let title = hit.title.as_deref()?;
            let album_dir = path.split('/').next().unwrap_or_default();
            Some((start, end, wikilink(album_dir, &hit.stem, title)))
        })
        .collect::<Vec<_>>();
    replacements.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut expanded = text.to_string();
    for (start, end, replacement) in replacements {
        if !expanded.is_char_boundary(start) || !expanded.is_char_boundary(end)
        {
            continue;
        }
        expanded.replace_range(start..end, &replacement);
    }
    expanded
}

pub(crate) fn wikilink(album_dir: &str, stem: &str, title: &str) -> String {
    format!("[[{album_dir}/{stem}|{}]]", alias_text(title))
}

pub(crate) fn links_success_copy(links: &[RecordRefLink]) -> Option<String> {
    if links.is_empty() {
        return None;
    }
    let count = links.len();
    let word = if count == 1 { "link" } else { "links" };
    let titles = links
        .iter()
        .map(|link| link.title.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("🔗 {count} {word} → {titles}"))
}

fn scan_region(source: &str, region: &RecordRefRegion) -> Vec<RecordRefToken> {
    let text = &region.text;
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if ch != '+' {
            index += ch_len;
            continue;
        }
        if escaped_plus_at(text, index)
            || !is_left_boundary(text, index)
            || is_protected(source, text, region.base, index, index + ch_len)
        {
            index += ch_len;
            continue;
        }
        if let Some(token) = lex_plus(text, index, region) {
            index = token.range.1.saturating_sub(region.base);
            tokens.push(token);
            continue;
        }
        index += ch_len;
    }
    tokens
}

fn is_left_boundary(text: &str, plus_at: usize) -> bool {
    if plus_at == 0 {
        return true;
    }
    text[..plus_at].chars().next_back().is_none_or(|previous| {
        previous.is_whitespace() || matches!(previous, '(' | '[' | '{')
    })
}

fn escaped_plus_at(text: &str, plus_at: usize) -> bool {
    let mut slashes = 0usize;
    let mut cursor = plus_at;
    while cursor > 0 && text.as_bytes()[cursor - 1] == b'\\' {
        slashes += 1;
        cursor -= 1;
    }
    slashes % 2 == 1 && is_left_boundary(text, cursor)
}

fn is_stem_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

fn stem_is_ref(stem: &str) -> bool {
    !stem.is_empty() && stem.chars().any(|ch| ch == '_' || ch.is_alphabetic())
}

fn lex_plus(
    text: &str,
    plus_at: usize,
    region: &RecordRefRegion,
) -> Option<RecordRefToken> {
    let after = plus_at + '+'.len_utf8();
    let mut stem_end = after;
    for (relative, ch) in text[after..].char_indices() {
        if !is_stem_char(ch) {
            break;
        }
        stem_end = after + relative + ch.len_utf8();
    }
    let stem = &text[after..stem_end];
    if !stem_is_ref(stem) {
        return None;
    }
    let rest = &text[stem_end..];
    let continuation = rest.chars().next();
    let second = rest.chars().nth(1);
    let glued = continuation.is_some_and(|ch| ch == '.' || ch == '/')
        && second.is_some_and(is_stem_char);
    let (kind, token_end) = if glued {
        let mut end = stem_end;
        let mut cursor = stem_end;
        while cursor < text.len() {
            let Some(ch) = text[cursor..].chars().next() else {
                break;
            };
            if ch == '.' || ch == '/' || is_stem_char(ch) {
                cursor += ch.len_utf8();
                end = cursor;
                continue;
            }
            break;
        }
        if continuation == Some('/') {
            let tail = &text[stem_end + '/'.len_utf8()..end];
            (
                RecordRefLexKind::CrossAlbum {
                    album: stem.to_string(),
                    tail: tail.to_string(),
                },
                end,
            )
        } else {
            (RecordRefLexKind::UnsupportedContinuation, end)
        }
    } else {
        let kind = match region.placement {
            RecordRefPlacement::CreateTitle => RecordRefLexKind::InTitle,
            RecordRefPlacement::NoteText => RecordRefLexKind::Ref,
        };
        (kind, stem_end)
    };
    let raw = text[plus_at..token_end].to_string();
    Some(RecordRefToken {
        range: (region.base + plus_at, region.base + token_end),
        stem_range: (region.base + after, region.base + stem_end),
        stem: stem.to_string(),
        raw,
        kind,
    })
}

fn is_protected(
    source: &str,
    region_text: &str,
    base: usize,
    start: usize,
    end: usize,
) -> bool {
    let abs_start = base + start;
    let abs_end = base + end;
    if is_protected_markup_range(source, abs_start, abs_end)
        || is_protected_markup_range(region_text, start, end)
    {
        return true;
    }
    comment_or_url_protected(region_text, start, end)
}

fn comment_or_url_protected(text: &str, start: usize, end: usize) -> bool {
    protected_inline_ranges(text)
        .into_iter()
        .any(|(range_start, range_end)| range_start < end && start < range_end)
}

fn protected_inline_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < text.len() {
        if text[index..].starts_with("%%")
            && let Some(relative) = text[index + 2..].find("%%")
        {
            let close = index + 2 + relative + 2;
            ranges.push((index, close));
            index = close;
            continue;
        }
        if text[index..].starts_with("<!--")
            && let Some(relative) = text[index + 4..].find("-->")
        {
            let close = index + 4 + relative + 3;
            ranges.push((index, close));
            index = close;
            continue;
        }
        if text[index..].starts_with("](") {
            let dest = index + 2;
            if let Some(relative) = text[dest..].find(')') {
                ranges.push((dest, dest + relative));
                index = dest + relative + 1;
                continue;
            }
        }
        if bytes[index] == b'<'
            && let Some(rest) = text.get(index + 1..)
            && (rest.starts_with("http://") || rest.starts_with("https://"))
            && let Some(relative) = rest.find('>')
        {
            ranges.push((index, index + 1 + relative + 1));
            index += 1 + relative + 1;
            continue;
        }
        if text[index..].starts_with("http://")
            || text[index..].starts_with("https://")
        {
            let scheme_len = if text[index..].starts_with("https://") {
                "https://".len()
            } else {
                "http://".len()
            };
            let mut close = index + scheme_len;
            while close < text.len() {
                let Some(ch) = text[close..].chars().next() else {
                    break;
                };
                if ch.is_whitespace()
                    || matches!(ch, ')' | ']' | '}' | '<' | '>' | '"' | '\'')
                {
                    break;
                }
                close += ch.len_utf8();
            }
            ranges.push((index, close));
            index = close;
            continue;
        }
        index += text[index..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(text: &str, placement: RecordRefPlacement) -> RecordRefRegion {
        RecordRefRegion {
            text: text.to_string(),
            base: 0,
            placement,
        }
    }

    fn kinds(text: &str) -> Vec<RecordRefLexKind> {
        scan_record_refs(text, &[region(text, RecordRefPlacement::NoteText)])
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    fn stems(text: &str) -> Vec<String> {
        scan_record_refs(text, &[region(text, RecordRefPlacement::NoteText)])
            .into_iter()
            .map(|token| token.stem)
            .collect()
    }

    fn raws(text: &str) -> Vec<String> {
        scan_record_refs(text, &[region(text, RecordRefPlacement::NoteText)])
            .into_iter()
            .map(|token| token.raw)
            .collect()
    }

    #[test]
    fn claims_letter_and_digit_leading_stems() {
        assert_eq!(
            stems("complements +plan_mode_is_a_gate"),
            vec!["plan_mode_is_a_gate"]
        );
        assert_eq!(stems("see +787_coffee"), vec!["787_coffee"]);
        assert_eq!(stems("(+beta)"), vec!["beta"]);
    }

    #[test]
    fn glued_and_numeric_forms_stay_literal() {
        for text in [
            "C++", "a+b", "Ctrl+C", "A+", "++x", r"\+x", "+1", "+5", "+1.5",
            "+", "+$5",
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn trailing_punctuation_stays_outside_the_token() {
        assert_eq!(raws("(see +beta)."), vec!["+beta"]);
        assert_eq!(raws("+beta's"), vec!["+beta"]);
    }

    #[test]
    fn glued_continuations_and_cross_album_are_claimed() {
        assert_eq!(raws("+beta.v2"), vec!["+beta.v2"]);
        assert!(matches!(
            kinds("+beta.v2")[0],
            RecordRefLexKind::UnsupportedContinuation
        ));
        assert_eq!(raws("+album/stem"), vec!["+album/stem"]);
        assert!(matches!(
            kinds("+album/stem")[0],
            RecordRefLexKind::CrossAlbum { .. }
        ));
    }

    #[test]
    fn create_title_marks_in_title() {
        let text = "See +agents_are_single_turn";
        let tokens = scan_record_refs(
            text,
            &[region(text, RecordRefPlacement::CreateTitle)],
        );
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, RecordRefLexKind::InTitle);
    }

    #[test]
    fn protected_markup_is_ignored() {
        for text in [
            "`+beta`",
            "[[page|+beta]]",
            "%% +beta %%",
            "<!-- +beta -->",
            "[x](https://example.com/+beta)",
            "<https://example.com/+beta>",
            "https://example.com/+beta",
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn wikilink_expansion_uses_alias_text() {
        assert_eq!(
            wikilink("eat", "ninja_sushi", "Ninja Sushi"),
            "[[eat/ninja_sushi|Ninja Sushi]]"
        );
        assert_eq!(wikilink("eat", "a", "A|B"), "[[eat/a|AB]]");
    }
}
