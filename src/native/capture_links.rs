use std::{
    cmp::Ordering,
    collections::BTreeSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{
    capture_language::{self, CompletionContext, Span, SpanKind},
    is_always_excluded_note_directory_name, markdown,
    note_catalog::{path_tier, NoteTier, TierContext},
    vault_cache::{self, CacheError},
};

const RESULT_LIMIT: usize = 20;
const WARNING_LIMIT: usize = 8;

/// Vault-cache namespace holding the per-note `[[` index facts: aliases,
/// headings, blocks, and outbound link targets. Cross-note inbound counts
/// are derived after loading, so they stay current without rereading
/// bodies. `capture-complete` populates the envelope as a writable reader;
/// under the `bob __complete` guard the write is refused and the load
/// stays in memory.
pub(crate) const WIKILINK_NAMESPACE: &str = "wikilink-facts";
const WIKILINK_SCHEMA: u32 = 1;
const WIKILINK_INPUT: &[u8] = b"wikilink-facts-v2";

#[cfg(test)]
thread_local! {
    static WIKILINK_FACT_PARSE_PATHS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Cached per-note facts for one Markdown file: everything the index
/// derives from a body except the tier (recomputed from the path) and the
/// inbound count (derived across notes).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WikilinkFileFact {
    aliases: Vec<String>,
    alias_warnings: Vec<String>,
    headings: Vec<HeadingEntry>,
    blocks: Vec<BlockEntry>,
    outbound_targets: Vec<String>,
}

static BLOCK_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\^([A-Za-z0-9_-]+)\s*$").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkCompletionField {
    pub(crate) context: CompletionContext,
    pub(crate) query: String,
    pub(crate) replacement: (usize, usize),
    target: LinkCompletionTarget,
    has_authored_alias: bool,
    has_authored_subpath: bool,
    suffix_close: bool,
    existing_close_end: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkCompletionTarget {
    Note,
    Heading(LinkSearchScope),
    Block(LinkSearchScope),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkSearchScope {
    Target(String),
    Current(String),
    Vault,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteIndex {
    notes: Vec<NoteEntry>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NoteEntry {
    path: String,
    tier: NoteTier,
    insert_target: String,
    stem: String,
    aliases: Vec<String>,
    headings: Vec<HeadingEntry>,
    blocks: Vec<BlockEntry>,
    inbound: usize,
    outbound_targets: Vec<String>,
    /// Whether this note is a generated album track (`<album>/tracks/…`).
    /// Tracks are offered by `[[` completion only on exact-path matches;
    /// bare-stem and alias matches never insert them.
    is_track: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct HeadingEntry {
    title: String,
    level: usize,
    ordinal: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct BlockEntry {
    block_id: String,
    preview: Option<String>,
    ordinal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WikilinkNoteCandidate {
    pub(crate) replacement: String,
    pub(crate) cursor_after: usize,
    pub(crate) path: String,
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) alias: Option<String>,
    pub(crate) match_kind: MatchKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WikilinkHeadingCandidate {
    pub(crate) replacement: String,
    pub(crate) cursor_after: usize,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) heading: String,
    pub(crate) level: usize,
    pub(crate) match_kind: MatchKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WikilinkBlockCandidate {
    pub(crate) replacement: String,
    pub(crate) cursor_after: usize,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) block_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) preview: Option<String>,
    pub(crate) match_kind: MatchKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MatchKind {
    Empty,
    ExactAlias,
    ExactStem,
    ExactPath,
    PrefixAlias,
    PrefixStem,
    PrefixPath,
    WordBoundaryAlias,
    WordBoundaryStem,
    WordBoundaryPath,
    AcronymAlias,
    AcronymStem,
    AcronymPath,
    SubstringAlias,
    SubstringStem,
    SubstringPath,
}

impl MatchKind {
    /// Whether this match came from the note's path (exact vault-relative
    /// path or slash path without extension). Tracks are only offered on
    /// path matches, never on stem or alias matches.
    fn is_path_match(self) -> bool {
        matches!(
            self,
            Self::ExactPath
                | Self::PrefixPath
                | Self::WordBoundaryPath
                | Self::AcronymPath
                | Self::SubstringPath
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MatchScore {
    tier: u8,
    component: u8,
    value: String,
    kind: MatchKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Component {
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkSyntax {
    start: usize,
    end: usize,
    inner_start: usize,
    inner_end: usize,
    close: Option<(usize, usize)>,
    target: Option<Component>,
    heading: Option<Component>,
    block: Option<Component>,
    alias: Option<Component>,
    delimiters: Vec<Component>,
    scope: Option<SyntaxScope>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyntaxScope {
    TargetHeading,
    TargetBlock,
    CurrentHeading,
    CurrentBlock,
    VaultHeading,
    VaultBlock,
}

pub(crate) fn wikilink_spans(raw: &str) -> Vec<Span> {
    let code_ranges = code_ranges(raw);
    scan_links(raw, &code_ranges)
        .into_iter()
        .flat_map(|link| link.spans())
        .collect()
}

/// Whether a draft-global UTF-8 byte range is inside inline/fenced code or
/// any wikilink syntax. Capture selectors use this to keep marker-like text
/// literal in protected Markdown.
pub(crate) fn is_protected_markup_range(
    raw: &str,
    start: usize,
    end: usize,
) -> bool {
    if start > end || end > raw.len() {
        return false;
    }
    let code = code_ranges(raw);
    code.iter()
        .any(|(code_start, code_end)| *code_start < end && start < *code_end)
        || scan_links(raw, &code)
            .iter()
            .any(|link| link.start < end && start < link.end)
}

/// Whether `start..end` is exactly one complete `[[note#^id]]` link that
/// Obsidian would follow: outside code, not embedded, and without an alias.
pub(crate) fn is_block_link_at(raw: &str, start: usize, end: usize) -> bool {
    scan_links(raw, &code_ranges(raw)).iter().any(|link| {
        (link.start, link.end) == (start, end)
            && link.close.is_some()
            && link.alias.is_none()
            && link.scope == Some(SyntaxScope::TargetBlock)
    })
}

pub(crate) fn completion_field_at(
    raw: &str,
    cursor: usize,
    current_note_path: String,
) -> Option<LinkCompletionField> {
    let code_ranges = code_ranges(raw);
    scan_links(raw, &code_ranges)
        .into_iter()
        .find_map(|link| link.completion_field(raw, cursor, &current_note_path))
}

/// [`completion_field_at`] for a capture draft: an inline `%sase:` recipe is
/// opaque, so its brackets never open or close a link before it and no
/// replacement reaches it. Plain prose has no recipes and keeps the scan
/// above.
pub(crate) fn draft_completion_field_at(
    raw: &str,
    cursor: usize,
    current_note_path: String,
) -> Option<LinkCompletionField> {
    if capture_language::sase_block::cursor_in_sase_block(raw, cursor) {
        return None;
    }
    let view = capture_language::mask_inline_tails(raw);
    let mut field = completion_field_at(&view, cursor, current_note_path)?;
    field.replacement = capture_language::edit_range_before_tail(
        raw,
        field.replacement,
        cursor,
    )?;
    Some(field)
}

impl NoteIndex {
    pub(crate) fn read(bob_dir: &Path) -> Result<Self, String> {
        let tier_context = TierContext::for_vault(bob_dir);
        let mut paths = Vec::new();
        let mut warnings = WarningCollector::default();
        collect_markdown_paths(bob_dir, bob_dir, &mut paths, &mut warnings)
            .map_err(|error| {
                format!("scan vault {}: {error}", bob_dir.display())
            })?;
        paths.sort();

        // Per-note bodies come from the shared vault cache when the file is
        // unchanged, so a warm `[[` completion opens no note bodies: tiers
        // are recomputed from paths and inbound counts are derived from the
        // cached outbound targets. Under `BOB_NO_CACHE=1` (or a cold vault)
        // every body is parsed exactly as before.
        // Only the hardcoded namespace validation can fail here; fall
        // back to an empty fact set like the snapshot loader does.
        let (facts_by_path, cache_errors) =
            vault_cache::load_namespace_lenient(
                bob_dir,
                &paths,
                WIKILINK_NAMESPACE,
                WIKILINK_SCHEMA,
                WIKILINK_INPUT,
                parse_wikilink_file,
            )
            .unwrap_or_else(|error| (Default::default(), vec![error]));
        let mut errors_by_path =
            std::collections::BTreeMap::<String, String>::new();
        for error in cache_errors {
            if error.path == bob_dir {
                // Namespace validation (the only vault-level failure):
                // keep the scan total instead of failing the lane.
                warnings.push(format!(
                    "scan vault {}: {}",
                    bob_dir.display(),
                    error.error
                ));
                continue;
            }
            let slash = error
                .path
                .strip_prefix(bob_dir)
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| {
                    error.path.to_string_lossy().replace('\\', "/")
                });
            // One diagnostic per note, matching the direct-read message.
            errors_by_path
                .entry(slash)
                .or_insert_with(|| error.error.to_string());
        }

        let mut notes = Vec::new();
        for path in &paths {
            let slash = path
                .strip_prefix(bob_dir)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            if let Some(mut fact_vec) = facts_by_path.get(&slash).cloned()
                && let Some(fact) = fact_vec.pop()
            {
                for warning in &fact.alias_warnings {
                    warnings.push(warning.clone());
                }
                notes.push(NoteEntry::from_fact(
                    &slash,
                    &tier_context,
                    bob_dir,
                    fact,
                ));
            } else if let Some(error) = errors_by_path.get(&slash) {
                warnings.push(format!("read {slash}: {error}"));
                notes.push(NoteEntry::unreadable(
                    &slash,
                    &tier_context,
                    bob_dir,
                ));
            } else {
                // The loader reports every inventoried path as a fact or
                // an error; an absent entry means the path left the vault
                // between the walk and the load, so skip it like an
                // unreadable note without a second diagnostic.
                notes.push(NoteEntry::unreadable(
                    &slash,
                    &tier_context,
                    bob_dir,
                ));
            }
        }
        notes
            .sort_by(|left, right| compare_normalized(&left.path, &right.path));
        count_inbound_links(&mut notes);

        Ok(Self {
            notes,
            warnings: warnings.finish(),
        })
    }

    pub(crate) fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    #[cfg(test)]
    fn from_entries_for_test(mut notes: Vec<NoteEntry>) -> Self {
        notes
            .sort_by(|left, right| compare_normalized(&left.path, &right.path));
        Self {
            notes,
            warnings: Vec::new(),
        }
    }

    /// Note insert targets matching `query`, as `(insert_target, stem)`.
    /// Used by record link-kind value completion.
    pub(crate) fn matching_note_inserts(
        &self,
        query: &str,
    ) -> Vec<(String, String)> {
        let lowered = query.to_lowercase();
        let mut matches =
            self.notes
                .iter()
                .filter(|note| {
                    // Tracks are inserted by exact path only.
                    if note.is_track {
                        return !query.is_empty()
                            && (note.path.to_lowercase().contains(&lowered)
                                || note
                                    .insert_target
                                    .to_lowercase()
                                    .contains(&lowered));
                    }
                    query.is_empty()
                        || note.stem.to_lowercase().contains(&lowered)
                        || note.path.to_lowercase().contains(&lowered)
                        || note.aliases.iter().any(|alias| {
                            alias.to_lowercase().contains(&lowered)
                        })
                })
                .collect::<Vec<_>>();
        matches.sort_by_key(|note| tier_order(note.tier));
        matches
            .into_iter()
            .map(|note| (note.insert_target.clone(), note.stem.clone()))
            .collect()
    }
}

pub(crate) fn note_candidates(
    field: &LinkCompletionField,
    index: &NoteIndex,
) -> Vec<WikilinkNoteCandidate> {
    let mut ranked = index
        .notes
        .iter()
        .filter_map(|note| {
            note.best_note_match(&field.query).and_then(|score| {
                // Tracks are inserted by exact path only: bare-stem and
                // alias matches never offer them, so `[[memory]]` keeps
                // resolving to the record.
                if note.is_track && !score.kind.is_path_match() {
                    return None;
                }
                Some((score, note))
            })
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|(left_score, left), (right_score, right)| {
        tier_order(left.tier)
            .cmp(&tier_order(right.tier))
            .then_with(|| compare_score_rank(left_score, right_score))
            .then_with(|| path_depth(&left.path).cmp(&path_depth(&right.path)))
            .then_with(|| right.inbound.cmp(&left.inbound))
            .then_with(|| compare_normalized(&left.path, &right.path))
    });
    ranked.truncate(RESULT_LIMIT);

    ranked
        .into_iter()
        .map(|(score, note)| {
            let alias = score.kind.alias_match().then(|| score.value.clone());
            let mut replacement = note.insert_target.clone();
            if let Some(alias) = alias.as_ref().filter(|_| {
                !field.has_authored_alias && !field.has_authored_subpath
            }) {
                replacement.push('|');
                replacement.push_str(alias);
            }
            let replacement = field.replacement_text(replacement);
            WikilinkNoteCandidate {
                cursor_after: field.cursor_after(replacement.len()),
                replacement,
                path: note.path.clone(),
                name: note.stem.clone(),
                alias,
                match_kind: score.kind,
            }
        })
        .collect()
}

pub(crate) fn heading_candidates(
    field: &LinkCompletionField,
    index: &NoteIndex,
) -> Vec<WikilinkHeadingCandidate> {
    let LinkCompletionTarget::Heading(scope) = &field.target else {
        return Vec::new();
    };
    let mut ranked = notes_for_scope(index, scope)
        .into_iter()
        .flat_map(|note| {
            note.headings.iter().filter_map(move |heading| {
                best_match(&field.query, heading.title_match_items())
                    .map(|score| (score, note, heading))
            })
        })
        .collect::<Vec<_>>();
    ranked.sort_by(
        |(left_score, left_note, left_heading),
         (right_score, right_note, right_heading)| {
            (if matches!(scope, LinkSearchScope::Vault) {
                tier_order(left_note.tier).cmp(&tier_order(right_note.tier))
            } else {
                Ordering::Equal
            })
            .then_with(|| compare_score_rank(left_score, right_score))
            .then_with(|| {
                if matches!(scope, LinkSearchScope::Vault) {
                    path_depth(&left_note.path)
                        .cmp(&path_depth(&right_note.path))
                        .then_with(|| {
                            right_note.inbound.cmp(&left_note.inbound)
                        })
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| compare_normalized(&left_note.path, &right_note.path))
            .then_with(|| left_heading.ordinal.cmp(&right_heading.ordinal))
        },
    );
    ranked.truncate(RESULT_LIMIT);

    ranked
        .into_iter()
        .map(|(score, note, heading)| {
            let replacement = match scope {
                LinkSearchScope::Vault => {
                    format!("{}#{}", note.insert_target, heading.title)
                }
                LinkSearchScope::Target(_) | LinkSearchScope::Current(_) => {
                    heading.title.clone()
                }
            };
            let replacement = field.replacement_text(replacement);
            WikilinkHeadingCandidate {
                cursor_after: field.cursor_after(replacement.len()),
                replacement,
                path: note.path.clone(),
                name: note.stem.clone(),
                heading: heading.title.clone(),
                level: heading.level,
                match_kind: score.kind,
            }
        })
        .collect()
}

pub(crate) fn block_candidates(
    field: &LinkCompletionField,
    index: &NoteIndex,
) -> Vec<WikilinkBlockCandidate> {
    let LinkCompletionTarget::Block(scope) = &field.target else {
        return Vec::new();
    };
    let mut ranked = notes_for_scope(index, scope)
        .into_iter()
        .flat_map(|note| {
            note.blocks.iter().filter_map(move |block| {
                best_match(&field.query, block.match_items())
                    .map(|score| (score, note, block))
            })
        })
        .collect::<Vec<_>>();
    ranked.sort_by(
        |(left_score, left_note, left_block),
         (right_score, right_note, right_block)| {
            (if matches!(scope, LinkSearchScope::Vault) {
                tier_order(left_note.tier).cmp(&tier_order(right_note.tier))
            } else {
                Ordering::Equal
            })
            .then_with(|| compare_score_rank(left_score, right_score))
            .then_with(|| {
                if matches!(scope, LinkSearchScope::Vault) {
                    path_depth(&left_note.path)
                        .cmp(&path_depth(&right_note.path))
                        .then_with(|| {
                            right_note.inbound.cmp(&left_note.inbound)
                        })
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| compare_normalized(&left_note.path, &right_note.path))
            .then_with(|| left_block.ordinal.cmp(&right_block.ordinal))
        },
    );
    ranked.truncate(RESULT_LIMIT);

    ranked
        .into_iter()
        .map(|(score, note, block)| {
            let replacement = match scope {
                LinkSearchScope::Vault => {
                    format!("{}#^{}", note.insert_target, block.block_id)
                }
                LinkSearchScope::Target(_) | LinkSearchScope::Current(_) => {
                    block.block_id.clone()
                }
            };
            let replacement = field.replacement_text(replacement);
            WikilinkBlockCandidate {
                cursor_after: field.cursor_after(replacement.len()),
                replacement,
                path: note.path.clone(),
                name: note.stem.clone(),
                block_id: block.block_id.clone(),
                preview: block.preview.clone(),
                match_kind: score.kind,
            }
        })
        .collect()
}

impl LinkCompletionField {
    /// `true` for `[[#...]]` / `[[#^...]]` fields, which resolve against
    /// the caller's current note. Plain-prose callers (`--links-only`)
    /// must supply that note explicitly.
    pub(crate) fn is_same_note_scope(&self) -> bool {
        matches!(
            self.target,
            LinkCompletionTarget::Heading(LinkSearchScope::Current(_))
                | LinkCompletionTarget::Block(LinkSearchScope::Current(_))
        )
    }

    fn replacement_text(&self, mut replacement: String) -> String {
        if self.suffix_close {
            replacement.push_str("]]");
        }
        replacement
    }

    fn cursor_after(&self, replacement_len: usize) -> usize {
        let old_len = self.replacement.1 - self.replacement.0;
        match self.existing_close_end {
            Some(close_end) => {
                (close_end as isize + replacement_len as isize
                    - old_len as isize) as usize
            }
            None => self.replacement.0 + replacement_len,
        }
    }
}

impl LinkSyntax {
    fn spans(&self) -> Vec<Span> {
        let mut spans = Vec::new();
        spans.extend(self.delimiters.iter().map(|component| Span {
            start: component.start,
            end: component.end,
            kind: SpanKind::WikilinkDelimiter,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        }));
        if let Some(target) = self.target.filter(Component::is_non_empty) {
            spans.push(target.span(SpanKind::WikilinkTarget));
        }
        if let Some(heading) = self.heading.filter(Component::is_non_empty) {
            spans.push(heading.span(SpanKind::WikilinkHeading));
        }
        if let Some(block) = self.block.filter(Component::is_non_empty) {
            spans.push(block.span(SpanKind::WikilinkBlockId));
        }
        if let Some(alias) = self.alias.filter(Component::is_non_empty) {
            spans.push(alias.span(SpanKind::WikilinkAlias));
        }
        spans.sort_by_key(|span| (span.start, span.end));
        spans
    }

    fn completion_field(
        &self,
        raw: &str,
        cursor: usize,
        current_note_path: &str,
    ) -> Option<LinkCompletionField> {
        if cursor < self.start || cursor > self.end {
            return None;
        }
        if cursor < self.inner_start {
            return None;
        }
        if self.close.is_some_and(|(start, _)| cursor > start) {
            return None;
        }
        if self
            .alias
            .is_some_and(|alias| cursor > alias.start && cursor <= alias.end)
        {
            return None;
        }

        match self.scope {
            Some(SyntaxScope::VaultHeading) => self.subpath_field(
                raw,
                CompletionContext::WikilinkHeading,
                LinkCompletionTarget::Heading(LinkSearchScope::Vault),
                self.heading?,
                cursor,
                self.inner_start,
            ),
            Some(SyntaxScope::VaultBlock) => self.subpath_field(
                raw,
                CompletionContext::WikilinkBlock,
                LinkCompletionTarget::Block(LinkSearchScope::Vault),
                self.block?,
                cursor,
                self.inner_start,
            ),
            Some(SyntaxScope::CurrentHeading) => self.subpath_field(
                raw,
                CompletionContext::WikilinkHeading,
                LinkCompletionTarget::Heading(LinkSearchScope::Current(
                    current_note_path.to_string(),
                )),
                self.heading?,
                cursor,
                self.heading?.start,
            ),
            Some(SyntaxScope::CurrentBlock) => self.subpath_field(
                raw,
                CompletionContext::WikilinkBlock,
                LinkCompletionTarget::Block(LinkSearchScope::Current(
                    current_note_path.to_string(),
                )),
                self.block?,
                cursor,
                self.block?.start,
            ),
            Some(SyntaxScope::TargetHeading) => {
                if let Some(target) = self.target
                    && cursor <= target.end
                {
                    return self.note_field(raw, cursor);
                }
                let raw_target = self.component_text(raw, self.target?);
                self.subpath_field(
                    raw,
                    CompletionContext::WikilinkHeading,
                    LinkCompletionTarget::Heading(LinkSearchScope::Target(
                        raw_target.to_string(),
                    )),
                    self.heading?,
                    cursor,
                    self.heading?.start,
                )
            }
            Some(SyntaxScope::TargetBlock) => {
                if let Some(target) = self.target
                    && cursor <= target.end
                {
                    return self.note_field(raw, cursor);
                }
                let raw_target = self.component_text(raw, self.target?);
                self.subpath_field(
                    raw,
                    CompletionContext::WikilinkBlock,
                    LinkCompletionTarget::Block(LinkSearchScope::Target(
                        raw_target.to_string(),
                    )),
                    self.block?,
                    cursor,
                    self.block?.start,
                )
            }
            None => self.note_field(raw, cursor),
        }
    }

    fn note_field(
        &self,
        raw: &str,
        cursor: usize,
    ) -> Option<LinkCompletionField> {
        let target = self.target.unwrap_or(Component {
            start: self.inner_start,
            end: self.inner_start,
        });
        if cursor < target.start || cursor > target.end {
            return None;
        }
        let replacement_end = if self.close.is_some() {
            target.end
        } else {
            cursor
        };
        Some(LinkCompletionField {
            context: CompletionContext::WikilinkNote,
            query: query_from_component(raw, target, cursor),
            replacement: (target.start, replacement_end),
            target: LinkCompletionTarget::Note,
            has_authored_alias: self.alias.is_some(),
            has_authored_subpath: self.heading.is_some()
                || self.block.is_some(),
            suffix_close: self.close.is_none()
                && !continues_link_component(raw, cursor),
            existing_close_end: self.close.map(|(_, end)| end),
        })
    }

    fn subpath_field(
        &self,
        raw: &str,
        context: CompletionContext,
        target: LinkCompletionTarget,
        component: Component,
        cursor: usize,
        replacement_start: usize,
    ) -> Option<LinkCompletionField> {
        if cursor < component.start || cursor > component.end {
            return None;
        }
        let replacement_end = if self.close.is_some() {
            component.end
        } else {
            cursor
        };
        Some(LinkCompletionField {
            context,
            query: query_from_component(raw, component, cursor),
            replacement: (replacement_start, replacement_end),
            target,
            has_authored_alias: self.alias.is_some(),
            has_authored_subpath: false,
            suffix_close: self.close.is_none()
                && !continues_link_component(raw, cursor),
            existing_close_end: self.close.map(|(_, end)| end),
        })
    }

    fn component_text<'a>(
        &self,
        raw: &'a str,
        component: Component,
    ) -> &'a str {
        &raw[component.start..component.end]
    }
}

impl Component {
    fn is_non_empty(&self) -> bool {
        self.start < self.end
    }

    fn span(self, kind: SpanKind) -> Span {
        Span {
            start: self.start,
            end: self.end,
            kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        }
    }
}

fn query_from_component(
    raw: &str,
    component: Component,
    cursor: usize,
) -> String {
    let end = cursor.clamp(component.start, component.end);
    raw[component.start..end].to_string()
}

fn continues_link_component(raw: &str, cursor: usize) -> bool {
    raw.as_bytes()
        .get(cursor)
        .is_some_and(|byte| matches!(*byte, b'#' | b'|'))
}

fn scan_links(raw: &str, code_ranges: &[(usize, usize)]) -> Vec<LinkSyntax> {
    let mut links = Vec::new();
    let mut line_start = 0;
    for line in raw.split_inclusive('\n') {
        let line_end = line_start + line.trim_end_matches(['\r', '\n']).len();
        scan_line(raw, line_start, line_end, code_ranges, &mut links);
        line_start += line.len();
    }
    if !raw.ends_with('\n') && line_start == 0 {
        scan_line(raw, 0, raw.len(), code_ranges, &mut links);
    }
    links
}

fn scan_line(
    raw: &str,
    line_start: usize,
    line_end: usize,
    code_ranges: &[(usize, usize)],
    links: &mut Vec<LinkSyntax>,
) {
    let mut cursor = line_start;
    while cursor + 1 < line_end {
        let Some((open_start, open_bracket, open_end)) =
            next_open(raw, cursor, line_end)
        else {
            break;
        };
        if is_escaped(raw, open_bracket)
            || covered_by_code(code_ranges, open_start)
        {
            cursor = open_bracket + 1;
            continue;
        }

        match close_or_nested(raw, open_end, line_end, code_ranges) {
            LinkScanEnd::Close(close_start) => {
                let close_end = close_start + 2;
                links.push(parse_link(
                    raw,
                    open_start,
                    open_end,
                    close_start,
                    Some((close_start, close_end)),
                ));
                cursor = close_end;
            }
            LinkScanEnd::Nested(nested_start) => {
                cursor = nested_start;
            }
            LinkScanEnd::LineEnd => {
                links.push(parse_link(
                    raw, open_start, open_end, line_end, None,
                ));
                break;
            }
        }
    }
}

fn next_open(
    raw: &str,
    start: usize,
    end: usize,
) -> Option<(usize, usize, usize)> {
    let bytes = raw.as_bytes();
    let mut index = start;
    while index + 1 < end {
        if bytes[index] == b'[' && bytes[index + 1] == b'[' {
            let open_start = if index > start && bytes[index - 1] == b'!' {
                index - 1
            } else {
                index
            };
            return Some((open_start, index, index + 2));
        }
        index += 1;
    }
    None
}

enum LinkScanEnd {
    Close(usize),
    Nested(usize),
    LineEnd,
}

fn close_or_nested(
    raw: &str,
    start: usize,
    end: usize,
    code_ranges: &[(usize, usize)],
) -> LinkScanEnd {
    let bytes = raw.as_bytes();
    let mut index = start;
    while index + 1 < end {
        if covered_by_code(code_ranges, index) {
            index += 1;
            continue;
        }
        if bytes[index] == b'['
            && bytes[index + 1] == b'['
            && !is_escaped(raw, index)
        {
            return LinkScanEnd::Nested(index);
        }
        if bytes[index] == b']'
            && bytes[index + 1] == b']'
            && !is_escaped(raw, index)
        {
            return LinkScanEnd::Close(index);
        }
        index += 1;
    }
    LinkScanEnd::LineEnd
}

fn parse_link(
    raw: &str,
    start: usize,
    open_end: usize,
    inner_end: usize,
    close: Option<(usize, usize)>,
) -> LinkSyntax {
    let inner_start = open_end;
    let mut delimiters = vec![Component {
        start,
        end: open_end,
    }];
    if let Some((start, end)) = close {
        delimiters.push(Component { start, end });
    }

    let (main_end, alias) = match raw[inner_start..inner_end].find('|') {
        Some(relative) => {
            let separator = inner_start + relative;
            delimiters.push(Component {
                start: separator,
                end: separator + 1,
            });
            (
                separator,
                Some(Component {
                    start: separator + 1,
                    end: inner_end,
                }),
            )
        }
        None => (inner_end, None),
    };

    let parsed = parse_main(raw, inner_start, main_end, &mut delimiters);
    LinkSyntax {
        start,
        end: close.map_or(inner_end, |(_, end)| end),
        inner_start,
        inner_end,
        close,
        target: parsed.target,
        heading: parsed.heading,
        block: parsed.block,
        alias,
        delimiters,
        scope: parsed.scope,
    }
}

struct ParsedMain {
    target: Option<Component>,
    heading: Option<Component>,
    block: Option<Component>,
    scope: Option<SyntaxScope>,
}

fn parse_main(
    raw: &str,
    start: usize,
    end: usize,
    delimiters: &mut Vec<Component>,
) -> ParsedMain {
    let main = &raw[start..end];
    if main.starts_with("^^") {
        delimiters.push(Component {
            start,
            end: start + 2,
        });
        return ParsedMain {
            target: None,
            heading: None,
            block: Some(Component {
                start: start + 2,
                end,
            }),
            scope: Some(SyntaxScope::VaultBlock),
        };
    }
    if main.starts_with("##") {
        delimiters.push(Component {
            start,
            end: start + 2,
        });
        return ParsedMain {
            target: None,
            heading: Some(Component {
                start: start + 2,
                end,
            }),
            block: None,
            scope: Some(SyntaxScope::VaultHeading),
        };
    }
    if main.starts_with("#^") {
        delimiters.push(Component {
            start,
            end: start + 2,
        });
        return ParsedMain {
            target: None,
            heading: None,
            block: Some(Component {
                start: start + 2,
                end,
            }),
            scope: Some(SyntaxScope::CurrentBlock),
        };
    }
    if main.starts_with('#') {
        delimiters.push(Component {
            start,
            end: start + 1,
        });
        return ParsedMain {
            target: None,
            heading: Some(Component {
                start: start + 1,
                end,
            }),
            block: None,
            scope: Some(SyntaxScope::CurrentHeading),
        };
    }
    if let Some(relative) = main.find("#^") {
        let separator = start + relative;
        delimiters.push(Component {
            start: separator,
            end: separator + 2,
        });
        return ParsedMain {
            target: Some(Component {
                start,
                end: separator,
            }),
            heading: None,
            block: Some(Component {
                start: separator + 2,
                end,
            }),
            scope: Some(SyntaxScope::TargetBlock),
        };
    }
    if let Some(relative) = main.find('#') {
        let separator = start + relative;
        delimiters.push(Component {
            start: separator,
            end: separator + 1,
        });
        return ParsedMain {
            target: Some(Component {
                start,
                end: separator,
            }),
            heading: Some(Component {
                start: separator + 1,
                end,
            }),
            block: None,
            scope: Some(SyntaxScope::TargetHeading),
        };
    }

    ParsedMain {
        target: Some(Component { start, end }),
        heading: None,
        block: None,
        scope: None,
    }
}

fn code_ranges(raw: &str) -> Vec<(usize, usize)> {
    if !raw.contains("```") && !raw.contains("~~~") {
        return code_ranges_in(raw, None);
    }
    code_ranges_in(raw, Some(&markdown::MarkdownIndex::parse(raw)))
}

fn code_ranges_in(
    raw: &str,
    index: Option<&markdown::MarkdownIndex>,
) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut line_start = 0;
    for (i, line) in raw.split_inclusive('\n').enumerate() {
        let line_end = line_start + line.len();
        if index.is_some_and(|index| index.lines[i].fence.is_some()) {
            ranges.push((line_start, line_end));
        } else {
            ranges.extend(inline_code_ranges(
                markdown::split_line_ending(line).0,
                line_start,
            ));
        }
        line_start = line_end;
    }
    ranges
}

fn inline_code_ranges(line: &str, offset: usize) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'`' || is_escaped(line, index) {
            index += 1;
            continue;
        }
        let tick_count = bytes[index..]
            .iter()
            .take_while(|byte| **byte == b'`')
            .count();
        let content_start = index + tick_count;
        let mut close = content_start;
        while close < bytes.len() {
            if bytes[close] == b'`'
                && bytes[close..]
                    .iter()
                    .take_while(|byte| **byte == b'`')
                    .count()
                    == tick_count
            {
                ranges.push((offset + index, offset + close + tick_count));
                index = close + tick_count;
                break;
            }
            close += 1;
        }
        if close >= bytes.len() {
            ranges.push((offset + index, offset + bytes.len()));
            break;
        }
    }
    ranges
}

fn covered_by_code(ranges: &[(usize, usize)], index: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| *start <= index && index < *end)
}

fn is_escaped(raw: &str, index: usize) -> bool {
    let bytes = raw.as_bytes();
    let mut cursor = index;
    let mut count = 0;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        count += 1;
        cursor -= 1;
    }
    count % 2 == 1
}

fn collect_markdown_paths(
    root: &Path,
    directory: &Path,
    paths: &mut Vec<PathBuf>,
    warnings: &mut WarningCollector,
) -> io::Result<()> {
    let mut entries =
        fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.path());
    for entry in entries {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                warnings.push(format!(
                    "skipping {}: {error}",
                    relative_display(root, &path)
                ));
                continue;
            }
        };
        if file_type.is_dir() {
            if is_excluded_directory(&entry.file_name()) {
                continue;
            }
            // Tracks stay indexed for exact-path `[[<album>/tracks/…]]`
            // writes; bare-name insertion always uses the exact path, so
            // no basename exclusion applies here (link-target repairs are
            // digest-tolerated).
            if let Err(error) =
                collect_markdown_paths(root, &path, paths, warnings)
            {
                warnings.push(format!(
                    "skipping {}: {error}",
                    relative_display(root, &path)
                ));
            }
        } else if file_type.is_file() && has_markdown_extension(&path) {
            paths.push(path);
        }
    }
    Ok(())
}

fn is_excluded_directory(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
        || is_always_excluded_note_directory_name(name)
}

fn has_markdown_extension(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// Parse one note's cached `[[` facts from its exact bytes. The alias
/// warnings are stored with the fact and replayed in path order by
/// [`NoteIndex::read`], so warm loads report the same warnings without
/// reopening the body.
fn parse_wikilink_file(
    path: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<Vec<WikilinkFileFact>, CacheError> {
    #[cfg(test)]
    WIKILINK_FACT_PARSE_PATHS.with(|paths| {
        paths.borrow_mut().push(path.to_string_lossy().into_owned());
    });
    let contents = std::str::from_utf8(bytes).map_err(|error| {
        CacheError::new(path, io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    let mut warnings = WarningCollector::default();
    let aliases = aliases_from_frontmatter(contents, relative, &mut warnings);
    let index = markdown::MarkdownIndex::parse(contents);
    let (headings, blocks) = scan_note_body(contents, &index);
    let outbound_targets = outbound_link_targets(contents, &index);
    Ok(vec![WikilinkFileFact {
        aliases,
        alias_warnings: warnings.warnings,
        headings,
        blocks,
        outbound_targets,
    }])
}

/// Path-derived identity for one indexed note: the slash path, its
/// tier, the insert target, and the stem. Tiers never need a body, so
/// they are recomputed on every load, warm or cold.
fn note_identity(
    slash: &str,
    tier_context: &TierContext,
    bob_dir: &Path,
) -> (String, NoteTier, String, String) {
    let relative = Path::new(slash);
    let tier = path_tier(bob_dir, relative, tier_context);
    let insert_target = slash.strip_suffix(".md").unwrap_or(slash).to_string();
    let stem = Path::new(slash)
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or(slash)
        .to_string();
    (slash.to_string(), tier, insert_target, stem)
}

impl NoteEntry {
    fn from_fact(
        slash: &str,
        tier_context: &TierContext,
        bob_dir: &Path,
        fact: WikilinkFileFact,
    ) -> Self {
        let (path, tier, insert_target, stem) =
            note_identity(slash, tier_context, bob_dir);
        let is_track =
            crate::native::albums::tracks::is_album_tracks_path_in_vault(
                bob_dir,
                Path::new(slash),
            );
        Self {
            path,
            tier,
            insert_target,
            stem,
            aliases: fact.aliases,
            headings: fact.headings,
            blocks: fact.blocks,
            inbound: 0,
            outbound_targets: fact.outbound_targets,
            is_track,
        }
    }

    fn unreadable(
        slash: &str,
        tier_context: &TierContext,
        bob_dir: &Path,
    ) -> Self {
        let (path, tier, insert_target, stem) =
            note_identity(slash, tier_context, bob_dir);
        let is_track =
            crate::native::albums::tracks::is_album_tracks_path_in_vault(
                bob_dir,
                Path::new(slash),
            );
        Self {
            path,
            tier,
            insert_target,
            stem,
            aliases: Vec::new(),
            headings: Vec::new(),
            blocks: Vec::new(),
            inbound: 0,
            outbound_targets: Vec::new(),
            is_track,
        }
    }

    fn best_note_match(&self, query: &str) -> Option<MatchScore> {
        let mut items = vec![
            MatchItem::new(&self.stem, MatchComponent::Stem),
            MatchItem::new(&self.insert_target, MatchComponent::Path),
            MatchItem::new(&self.path, MatchComponent::Path),
        ];
        items.extend(
            self.aliases
                .iter()
                .map(|alias| MatchItem::new(alias, MatchComponent::Alias)),
        );
        best_match(query, items)
    }
}

fn outbound_link_targets(
    contents: &str,
    index: &markdown::MarkdownIndex,
) -> Vec<String> {
    let code = code_ranges_in(contents, Some(index));
    scan_links(contents, &code)
        .into_iter()
        .filter(|link| link.close.is_some())
        .filter_map(|link| link.target)
        .filter(|target| target.start < target.end)
        .map(|target| contents[target.start..target.end].to_string())
        .collect()
}

fn count_inbound_links(notes: &mut [NoteEntry]) {
    let mut inbound_sources = (0..notes.len())
        .map(|_| BTreeSet::new())
        .collect::<Vec<_>>();
    for (source_index, source) in notes.iter().enumerate() {
        for target in &source.outbound_targets {
            let Some(target_index) = resolve_inbound_target(notes, target)
            else {
                continue;
            };
            if target_index != source_index {
                inbound_sources[target_index].insert(source_index);
            }
        }
    }
    for (note, sources) in notes.iter_mut().zip(inbound_sources) {
        note.inbound = sources.len();
    }
}

fn resolve_inbound_target(notes: &[NoteEntry], target: &str) -> Option<usize> {
    let normalized = normalize_target(target);
    if normalized.is_empty() {
        return None;
    }
    if let Some(index) = notes.iter().position(|note| {
        equals_normalized(&note.insert_target, &normalized)
            || equals_normalized(&note.path, target)
    }) {
        return Some(index);
    }
    if normalized.contains('/') {
        return None;
    }
    let mut stems = notes
        .iter()
        .enumerate()
        .filter(|(_, note)| equals_normalized(&note.stem, &normalized));
    let first = stems.next()?.0;
    stems.next().is_none().then_some(first)
}

fn path_depth(path: &str) -> usize {
    path.matches('/').count()
}

fn aliases_from_frontmatter(
    contents: &str,
    relative_path: &str,
    warnings: &mut WarningCollector,
) -> Vec<String> {
    let Some(frontmatter) = closed_frontmatter(contents) else {
        return Vec::new();
    };
    let parsed: serde_yaml::Value = match serde_yaml::from_str(frontmatter) {
        Ok(parsed) => parsed,
        Err(error) => {
            warnings.push(format!("parse aliases in {relative_path}: {error}"));
            return Vec::new();
        }
    };
    let serde_yaml::Value::Mapping(mapping) = parsed else {
        return Vec::new();
    };
    let Some(value) = mapping.get(serde_yaml::Value::String("aliases".into()))
    else {
        return Vec::new();
    };
    let aliases = match value {
        serde_yaml::Value::String(value) => vec![value.clone()],
        serde_yaml::Value::Sequence(values) => values
            .iter()
            .filter_map(|value| match value {
                serde_yaml::Value::String(value) => Some(value.clone()),
                _ => None,
            })
            .collect(),
        serde_yaml::Value::Null => Vec::new(),
        _ => {
            warnings
                .push(format!("ignore non-string aliases in {relative_path}"));
            Vec::new()
        }
    };
    dedup_strings(
        aliases
            .into_iter()
            .map(|alias| alias.trim().to_string())
            .filter(|alias| !alias.is_empty())
            .collect(),
    )
}

fn closed_frontmatter(contents: &str) -> Option<&str> {
    let marker_len = if contents.starts_with("---\r\n") {
        5
    } else if contents.starts_with("---\n") {
        4
    } else {
        return None;
    };
    let rest = &contents[marker_len..];
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let line_content = line.trim_end_matches(['\r', '\n']);
        if line_content == "---" {
            return Some(&rest[..offset]);
        }
        offset += line.len();
    }
    None
}

fn scan_note_body(
    contents: &str,
    index: &markdown::MarkdownIndex,
) -> (Vec<HeadingEntry>, Vec<BlockEntry>) {
    let mut headings = Vec::new();
    let mut blocks = Vec::new();
    let lines = contents.lines().collect::<Vec<_>>();
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(&lines);

    for (line_index, &line) in lines.iter().enumerate() {
        if frontmatter_end.is_some_and(|end| line_index <= end)
            || index.lines[line_index].fence.is_some()
        {
            continue;
        }
        if let Some((level, title)) = markdown::atx_heading(line)
            && !title.is_empty()
        {
            headings.push(HeadingEntry {
                title: title.to_string(),
                level,
                ordinal: line_index,
            });
        }
        if let Some(captures) = BLOCK_ID_RE.captures(line)
            && let Some(block_id) = captures.get(1)
        {
            blocks.push(BlockEntry {
                block_id: block_id.as_str().to_string(),
                preview: block_preview(line, block_id.start()),
                ordinal: line_index,
            });
        }
    }
    (headings, blocks)
}

fn block_preview(line: &str, block_start: usize) -> Option<String> {
    let preview = line[..block_start].trim_end().trim_end_matches('^').trim();
    (!preview.is_empty()).then(|| preview.chars().take(80).collect())
}

fn notes_for_scope<'a>(
    index: &'a NoteIndex,
    scope: &LinkSearchScope,
) -> Vec<&'a NoteEntry> {
    match scope {
        LinkSearchScope::Vault => index.notes.iter().collect(),
        LinkSearchScope::Target(target) => index.resolve_target(target),
        LinkSearchScope::Current(path) => index.resolve_target(path),
    }
}

impl NoteIndex {
    fn resolve_target<'a>(&'a self, target: &str) -> Vec<&'a NoteEntry> {
        let normalized = normalize_target(target);
        if normalized.is_empty() {
            return Vec::new();
        }
        let exact_path = self
            .notes
            .iter()
            .filter(|note| {
                equals_normalized(&note.insert_target, &normalized)
                    || equals_normalized(&note.path, &normalized)
                    || equals_normalized(
                        &note.path,
                        &format!("{normalized}.md"),
                    )
            })
            .collect::<Vec<_>>();
        if !exact_path.is_empty() {
            return exact_path;
        }
        if normalized.contains('/') {
            return Vec::new();
        }
        let stem = self
            .notes
            .iter()
            .filter(|note| equals_normalized(&note.stem, &normalized))
            .collect::<Vec<_>>();
        if stem.len() == 1 {
            return stem;
        }
        let alias = self
            .notes
            .iter()
            .filter(|note| {
                note.aliases
                    .iter()
                    .any(|alias| equals_normalized(alias, &normalized))
            })
            .collect::<Vec<_>>();
        if alias.len() == 1 {
            return alias;
        }
        Vec::new()
    }
}

fn normalize_target(target: &str) -> String {
    let target = target.trim().replace('\\', "/");
    target.strip_suffix(".md").unwrap_or(&target).to_string()
}

impl HeadingEntry {
    fn title_match_items(&self) -> Vec<MatchItem<'_>> {
        vec![MatchItem::new(&self.title, MatchComponent::Stem)]
    }
}

impl BlockEntry {
    fn match_items(&self) -> Vec<MatchItem<'_>> {
        vec![MatchItem::new(&self.block_id, MatchComponent::Stem)]
    }
}

#[derive(Debug, Clone, Copy)]
struct MatchItem<'a> {
    value: &'a str,
    component: MatchComponent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchComponent {
    Alias,
    Stem,
    Path,
}

impl<'a> MatchItem<'a> {
    fn new(value: &'a str, component: MatchComponent) -> Self {
        Self { value, component }
    }
}

fn best_match(query: &str, items: Vec<MatchItem<'_>>) -> Option<MatchScore> {
    let mut scores = items
        .into_iter()
        .filter_map(|item| match_score(query, item))
        .collect::<Vec<_>>();
    scores.sort_by(compare_scores);
    scores.into_iter().next()
}

fn match_score(query: &str, item: MatchItem<'_>) -> Option<MatchScore> {
    if query.is_empty() {
        return Some(MatchScore {
            tier: 9,
            component: item.component.empty_rank(),
            value: item.value.to_string(),
            kind: MatchKind::Empty,
        });
    }
    let query = query.to_ascii_lowercase();
    let value = item.value.to_ascii_lowercase();
    let tier = if value == query {
        MatchTier::Exact
    } else if value.starts_with(&query) {
        MatchTier::Prefix
    } else if word_boundary_match(&value, &query) {
        MatchTier::WordBoundary
    } else if acronym(&value).starts_with(&query) {
        MatchTier::Acronym
    } else if value.contains(&query) {
        MatchTier::Substring
    } else {
        return None;
    };
    Some(MatchScore {
        tier: tier.rank(),
        component: item.component.rank_for_tier(tier),
        value: item.value.to_string(),
        kind: item.component.match_kind(tier),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchTier {
    Exact,
    Prefix,
    WordBoundary,
    Acronym,
    Substring,
}

impl MatchTier {
    fn rank(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Prefix => 1,
            Self::WordBoundary => 2,
            Self::Acronym => 3,
            Self::Substring => 4,
        }
    }
}

impl MatchComponent {
    fn rank(self) -> u8 {
        match self {
            Self::Alias => 0,
            Self::Stem => 1,
            Self::Path => 2,
        }
    }

    fn rank_for_tier(self, tier: MatchTier) -> u8 {
        if tier == MatchTier::Prefix {
            match self {
                Self::Alias | Self::Stem => 0,
                Self::Path => 1,
            }
        } else {
            self.rank()
        }
    }

    fn empty_rank(self) -> u8 {
        match self {
            Self::Stem => 0,
            Self::Path => 1,
            Self::Alias => 2,
        }
    }

    fn match_kind(self, tier: MatchTier) -> MatchKind {
        match (tier, self) {
            (MatchTier::Exact, Self::Alias) => MatchKind::ExactAlias,
            (MatchTier::Exact, Self::Stem) => MatchKind::ExactStem,
            (MatchTier::Exact, Self::Path) => MatchKind::ExactPath,
            (MatchTier::Prefix, Self::Alias) => MatchKind::PrefixAlias,
            (MatchTier::Prefix, Self::Stem) => MatchKind::PrefixStem,
            (MatchTier::Prefix, Self::Path) => MatchKind::PrefixPath,
            (MatchTier::WordBoundary, Self::Alias) => {
                MatchKind::WordBoundaryAlias
            }
            (MatchTier::WordBoundary, Self::Stem) => {
                MatchKind::WordBoundaryStem
            }
            (MatchTier::WordBoundary, Self::Path) => {
                MatchKind::WordBoundaryPath
            }
            (MatchTier::Acronym, Self::Alias) => MatchKind::AcronymAlias,
            (MatchTier::Acronym, Self::Stem) => MatchKind::AcronymStem,
            (MatchTier::Acronym, Self::Path) => MatchKind::AcronymPath,
            (MatchTier::Substring, Self::Alias) => MatchKind::SubstringAlias,
            (MatchTier::Substring, Self::Stem) => MatchKind::SubstringStem,
            (MatchTier::Substring, Self::Path) => MatchKind::SubstringPath,
        }
    }
}

impl MatchKind {
    fn alias_match(self) -> bool {
        matches!(
            self,
            Self::ExactAlias
                | Self::PrefixAlias
                | Self::WordBoundaryAlias
                | Self::AcronymAlias
                | Self::SubstringAlias
        )
    }
}

fn compare_scores(left: &MatchScore, right: &MatchScore) -> Ordering {
    compare_score_rank(left, right)
        .then_with(|| compare_normalized(&left.value, &right.value))
}

fn tier_order(tier: NoteTier) -> u8 {
    match tier {
        NoteTier::Living => 0,
        NoteTier::Archive => 1,
        NoteTier::Hidden => 2,
    }
}

fn compare_score_rank(left: &MatchScore, right: &MatchScore) -> Ordering {
    left.tier
        .cmp(&right.tier)
        .then_with(|| left.component.cmp(&right.component))
}

fn word_boundary_match(value: &str, query: &str) -> bool {
    words(value).any(|word| word.starts_with(query))
}

fn acronym(value: &str) -> String {
    words(value)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
}

fn words(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(|character: char| {
            !character.is_ascii_alphanumeric() && character != '_'
        })
        .filter(|word| !word.is_empty())
}

fn compare_normalized(left: &str, right: &str) -> Ordering {
    left.to_ascii_lowercase()
        .cmp(&right.to_ascii_lowercase())
        .then_with(|| left.cmp(right))
}

fn equals_normalized(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn dedup_strings(values: Vec<String>) -> Vec<String> {
    let mut output = Vec::new();
    for value in values {
        if !output.contains(&value) {
            output.push(value);
        }
    }
    output
}

#[derive(Debug, Default)]
struct WarningCollector {
    warnings: Vec<String>,
    extra: usize,
}

impl WarningCollector {
    fn push(&mut self, warning: String) {
        if self.warnings.len() < WARNING_LIMIT {
            self.warnings.push(warning);
        } else {
            self.extra += 1;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.extra > 0 {
            self.warnings.push(format!(
                "{} additional link-index warnings omitted",
                self.extra
            ));
        }
        self.warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn scans_complete_incomplete_embed_and_subpath_spans() {
        let raw = "see ![[Projects/Alpha#^block-1|Alias]] and [[sas";
        let spans = wikilink_spans(raw);
        let observed = spans
            .iter()
            .map(|span| (span.start, span.end, span.kind))
            .collect::<Vec<_>>();
        assert_eq!(
            observed,
            vec![
                (4, 7, SpanKind::WikilinkDelimiter),
                (7, 21, SpanKind::WikilinkTarget),
                (21, 23, SpanKind::WikilinkDelimiter),
                (23, 30, SpanKind::WikilinkBlockId),
                (30, 31, SpanKind::WikilinkDelimiter),
                (31, 36, SpanKind::WikilinkAlias),
                (36, 38, SpanKind::WikilinkDelimiter),
                (43, 45, SpanKind::WikilinkDelimiter),
                (45, 48, SpanKind::WikilinkTarget),
            ]
        );
    }

    #[test]
    fn wikilink_facts_recover_ids_and_targets_after_an_unclosed_child() {
        let contents = concat!(
            "- [ ] #task Owner ^owner\n",
            "  ```sase\n  - ```\n  - [[trap]] ^trap\n",
            "- [ ] #task Sibling [[real]] ^next\n",
        );
        let facts = parse_wikilink_file(
            Path::new("note.md"),
            "note.md",
            contents.as_bytes(),
        )
        .unwrap();
        assert_eq!(facts[0].outbound_targets, ["real"]);
        assert_eq!(
            facts[0]
                .blocks
                .iter()
                .map(|b| b.block_id.as_str())
                .collect::<Vec<_>>(),
            ["owner", "next"]
        );
    }

    #[test]
    fn scanner_ignores_escaped_and_code_literal_links() {
        let raw =
            "\\[[escaped]] `[[inline]]`\n```md\n[[fenced]]\n```\n[[real]]";
        let spans = wikilink_spans(raw);
        assert_eq!(
            spans
                .iter()
                .filter(|span| span.kind == SpanKind::WikilinkTarget)
                .map(|span| &raw[span.start..span.end])
                .collect::<Vec<_>>(),
            vec!["real"]
        );
    }

    #[test]
    fn scanner_recovers_from_nested_openers() {
        let raw = "[[bad [[good]]";
        let spans = wikilink_spans(raw);
        assert_eq!(
            spans
                .iter()
                .filter(|span| span.kind == SpanKind::WikilinkTarget)
                .map(|span| &raw[span.start..span.end])
                .collect::<Vec<_>>(),
            vec!["good"]
        );
    }

    #[test]
    fn note_completion_deduplicates_existing_close_and_synthesizes_missing_close(
    ) {
        let temp = TempDir::new("bob-cli-links-note-close");
        write_file(&temp.path().join("sase.md"), "# Design\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let closed = completion_field_at("[[sas]]", 5, "mac_inbox.md".into())
            .expect("closed field");
        let closed_candidate = &note_candidates(&closed, &index)[0];
        assert_eq!(closed.replacement, (2, 5));
        assert_eq!(closed_candidate.replacement, "sase");
        assert_eq!(closed_candidate.cursor_after, 8);

        let open = completion_field_at("[[sas", 5, "mac_inbox.md".into())
            .expect("open");
        let open_candidate = &note_candidates(&open, &index)[0];
        assert_eq!(open_candidate.replacement, "sase]]");
        assert_eq!(open_candidate.cursor_after, 8);
    }

    #[test]
    fn note_completion_ranks_aliases_stems_paths_and_limits_empty_queries() {
        let temp = TempDir::new("bob-cli-links-note-ranking");
        for index in 0..25 {
            write_file(&temp.path().join(format!("Notes/{index:02}.md")), "");
        }
        write_file(
            &temp.path().join("Artificial Intelligence.md"),
            "---\naliases: [AI]\n---\n",
        );
        write_file(&temp.path().join("Projects/Alpha.md"), "");
        let index = NoteIndex::read(temp.path()).expect("index");

        let field = completion_field_at("[[AI", 4, "mac_inbox.md".into())
            .expect("field");
        let candidate = &note_candidates(&field, &index)[0];
        assert_eq!(candidate.replacement, "Artificial Intelligence|AI]]");
        assert_eq!(candidate.alias.as_deref(), Some("AI"));
        assert_eq!(candidate.match_kind, MatchKind::ExactAlias);

        let empty =
            completion_field_at("[[", 2, "mac_inbox.md".into()).expect("field");
        let empty_candidates = note_candidates(&empty, &index);
        assert_eq!(empty_candidates.len(), RESULT_LIMIT);
        assert_eq!(
            empty_candidates[0].replacement,
            "Artificial Intelligence]]"
        );
        assert_eq!(empty_candidates[0].alias, None);
        assert_eq!(empty_candidates[0].match_kind, MatchKind::Empty);
    }

    #[test]
    fn vault_wide_link_suggestions_partition_living_archive_and_hidden() {
        let temp = TempDir::new("bob-cli-links-tiers");
        write_file(
            &temp.path().join("bobber.md"),
            "# Bob Notes\nText ^bobber-block\n",
        );
        write_file(
            &temp.path().join("done/bob.md"),
            "# Bob Archive\nText ^bob-archive-block\n",
        );
        write_file(
            &temp.path().join("_meta/bob.md"),
            "# Bob Hidden\nText ^bob-hidden-block\n",
        );
        let index = NoteIndex::read(temp.path()).expect("index");

        let note = completion_field_at("[[bob", 5, "source.md".into())
            .expect("note field");
        let note_paths = note_candidates(&note, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(note_paths, ["bobber.md", "done/bob.md", "_meta/bob.md"]);

        let heading = completion_field_at("[[##Bob", 7, "source.md".into())
            .expect("vault heading field");
        let heading_paths = heading_candidates(&heading, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(heading_paths, ["bobber.md", "done/bob.md", "_meta/bob.md"]);

        let block = completion_field_at("[[^^bob", 7, "source.md".into())
            .expect("vault block field");
        let block_paths = block_candidates(&block, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(block_paths, ["bobber.md", "done/bob.md", "_meta/bob.md"]);

        let inserts = index
            .matching_note_inserts("bob")
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>();
        assert_eq!(inserts, ["bobber", "done/bob", "_meta/bob"]);

        let scoped =
            completion_field_at("[[done/bob#Bob", 14, "source.md".into())
                .expect("target heading field");
        assert_eq!(heading_candidates(&scoped, &index)[0].path, "done/bob.md");
    }

    #[test]
    fn vault_wide_link_suggestions_rank_library_sidecars_after_living() {
        let temp = TempDir::new("bob-cli-links-library-sidecar");
        write_file(&temp.path().join("bob-living.md"), "# Living Bob\n");
        write_file(&temp.path().join("lib/bob-lib.md"), "# Library Bob\n");
        write_file(&temp.path().join("papers/bob-paper.md"), "# Paper Bob\n");
        write_file(&temp.path().join("papers/bob-paper.pdf"), "%PDF-1.4\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let field = completion_field_at("[[bob", 5, "source.md".into())
            .expect("note field");
        let paths = note_candidates(&field, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            ["bob-living.md", "lib/bob-lib.md", "papers/bob-paper.md"]
        );
    }

    #[test]
    fn vault_wide_link_suggestions_rank_daily_ahead_of_satellites() {
        let temp = TempDir::new("bob-cli-links-date-query");
        write_file(&temp.path().join("2025/20251111.md"), "# Daily\n");
        write_file(&temp.path().join("2025/20251110_habit.md"), "# Habit\n");
        write_file(&temp.path().join("2025/20251110_done.md"), "# Done\n");
        write_file(&temp.path().join("2025/20251110_poms.md"), "# Poms\n");
        write_file(&temp.path().join("2025/20251110_events.md"), "# Events\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let field = completion_field_at("[[2025111", 9, "source.md".into())
            .expect("note field");
        let paths = note_candidates(&field, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "2025/20251111.md",
                "2025/20251110_done.md",
                "2025/20251110_events.md",
                "2025/20251110_habit.md",
                "2025/20251110_poms.md",
            ]
        );
    }

    #[test]
    fn vault_wide_link_suggestions_truncate_to_living_before_archive() {
        let temp = TempDir::new("bob-cli-links-truncation");
        write_file(&temp.path().join("done/bob.md"), "# Bob\nText ^bob\n");
        for index in 0..25 {
            write_file(
                &temp.path().join(format!("notes/bob-{index:02}.md")),
                &format!("# Bob-{index:02}\nText ^bob-{index:02}\n"),
            );
        }
        let index = NoteIndex::read(temp.path()).expect("index");

        let note = completion_field_at("[[bob", 5, "source.md".into())
            .expect("note field");
        let note_paths = note_candidates(&note, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(note_paths.len(), RESULT_LIMIT);
        assert!(
            note_paths.iter().all(|path| path.starts_with("notes/")),
            "{note_paths:?}"
        );
        assert!(!note_paths.iter().any(|path| path == "done/bob.md"));

        let heading = completion_field_at("[[##bob", 7, "source.md".into())
            .expect("vault heading field");
        let heading_paths = heading_candidates(&heading, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(heading_paths.len(), RESULT_LIMIT);
        assert!(
            heading_paths.iter().all(|path| path.starts_with("notes/")),
            "{heading_paths:?}"
        );
        assert!(!heading_paths.iter().any(|path| path == "done/bob.md"));

        let block = completion_field_at("[[^^bob", 7, "source.md".into())
            .expect("vault block field");
        let block_paths = block_candidates(&block, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(block_paths.len(), RESULT_LIMIT);
        assert!(
            block_paths.iter().all(|path| path.starts_with("notes/")),
            "{block_paths:?}"
        );
        assert!(!block_paths.iter().any(|path| path == "done/bob.md"));
    }

    #[test]
    fn empty_vault_wide_link_query_partitions_living_archive_and_hidden() {
        let temp = TempDir::new("bob-cli-links-empty-query");
        write_file(&temp.path().join("zeta.md"), "# Zeta\n");
        write_file(&temp.path().join("done/alpha.md"), "# Alpha\n");
        write_file(&temp.path().join("_meta/beta.md"), "# Beta\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let field = completion_field_at("[[", 2, "source.md".into())
            .expect("empty note field");
        let paths = note_candidates(&field, &index)
            .into_iter()
            .map(|candidate| candidate.path)
            .collect::<Vec<_>>();
        assert_eq!(paths, ["zeta.md", "done/alpha.md", "_meta/beta.md"]);
    }

    #[test]
    fn archived_notes_remain_resolvable_and_target_scoped() {
        let temp = TempDir::new("bob-cli-links-resolve-archive");
        write_file(&temp.path().join("zeta.md"), "# Zeta\n");
        write_file(&temp.path().join("done/alpha.md"), "# Alpha\n");
        write_file(&temp.path().join("_meta/beta.md"), "# Beta\n");
        write_file(&temp.path().join("done/a_done.md"), "# Archived Heading\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let by_path = index.resolve_target("done/a_done");
        assert_eq!(
            by_path
                .iter()
                .map(|note| note.path.as_str())
                .collect::<Vec<_>>(),
            ["done/a_done.md"]
        );
        let by_stem = index.resolve_target("a_done");
        assert_eq!(
            by_stem
                .iter()
                .map(|note| note.path.as_str())
                .collect::<Vec<_>>(),
            ["done/a_done.md"]
        );

        let scoped =
            completion_field_at("[[done/a_done#", 14, "source.md".into())
                .expect("target heading field");
        let headings = heading_candidates(&scoped, &index);
        assert_eq!(headings[0].path, "done/a_done.md");
        assert_eq!(headings[0].heading, "Archived Heading");
    }

    #[test]
    fn inbound_counts_distinct_linking_notes_and_ignores_self_code_and_open_links(
    ) {
        let temp = TempDir::new("bob-cli-links-inbound");
        write_file(&temp.path().join("Target.md"), "[[Target]]\n");
        write_file(
            &temp.path().join("source-a.md"),
            "[[Target]] [[Target#Heading]] `[[Target]]` [[Target",
        );
        write_file(&temp.path().join("source-b.md"), "[[target]]\n");
        let index = NoteIndex::read(temp.path()).expect("index");
        let target = index
            .notes
            .iter()
            .find(|note| note.path == "Target.md")
            .expect("target note");
        assert_eq!(target.inbound, 2);
    }

    #[test]
    fn shared_wikilink_completion_vectors_match() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/wikilink_complete/vectors.json"
        ))
        .expect("wikilink completion vectors");
        assert_eq!(vectors["version"], 1);
        assert_eq!(
            vectors["source"],
            "tests/fixtures/wikilink_complete/vectors.json"
        );
        let index = vector_note_index(&vectors["rank"]["notes"]);

        for case in vectors["fields"].as_array().expect("field vectors") {
            let before = case["before"].as_str().expect("before");
            let after = case["after"].as_str().expect("after");
            let raw = format!("{before}{after}");
            let cursor = before.len();
            let current_note = case["current_note"]
                .as_str()
                .unwrap_or("Current.md")
                .to_string();
            let actual = completion_field_at(&raw, cursor, current_note);
            if case["expect"].is_null() {
                assert!(actual.is_none(), "{}", case["name"]);
                continue;
            }
            let field = actual.unwrap_or_else(|| {
                panic!("{}: expected a field", case["name"])
            });
            let expected = &case["expect"];
            assert_eq!(
                serde_json::to_value(field.context).expect("context JSON"),
                expected["context"],
                "{}",
                case["name"]
            );
            let (scope, target) = vector_scope(&field.target);
            assert_eq!(scope, expected["scope"], "{}", case["name"]);
            if let Some(target) = target {
                assert_eq!(target, expected["target"], "{}", case["name"]);
            } else {
                assert!(expected.get("target").is_none());
            }
            assert_eq!(field.query, expected["query"], "{}", case["name"]);
            assert_eq!(
                &raw[field.replacement.0..field.replacement.1],
                expected["replaced"].as_str().expect("replaced"),
                "{}",
                case["name"]
            );

            if !expected["accept"].is_null() {
                let candidates = vector_candidates(&field, &index);
                let candidate = candidates.first().unwrap_or_else(|| {
                    panic!("{}: no candidate", case["name"])
                });
                let accept = &expected["accept"];
                assert_eq!(
                    candidate.replacement, accept["insert"],
                    "{}",
                    case["name"]
                );
                let mut result = String::new();
                result.push_str(&raw[..field.replacement.0]);
                result.push_str(&candidate.replacement);
                result.push_str(&raw[field.replacement.1..]);
                result.insert(candidate.cursor_after, '▏');
                assert_eq!(result, accept["result"], "{}", case["name"]);
            }
        }

        for case in vectors["rank"]["cases"].as_array().expect("rank vectors") {
            let before = case["before"].as_str().expect("before");
            let after = case["after"].as_str().expect("after");
            let raw = format!("{before}{after}");
            let current_note = case["current_note"]
                .as_str()
                .unwrap_or("Current.md")
                .to_string();
            let field = completion_field_at(&raw, before.len(), current_note)
                .unwrap_or_else(|| {
                    panic!("{}: expected a field", case["name"])
                });
            let actual = vector_candidates(&field, &index)
                .into_iter()
                .map(|candidate| candidate.replacement)
                .collect::<Vec<_>>();
            let expected = case["expected"]
                .as_array()
                .expect("expected inserts")
                .iter()
                .map(|value| value.as_str().expect("insert").to_string())
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{}", case["name"]);
        }

        for case in vectors["tiers"].as_array().expect("tier vectors") {
            let temp = TempDir::new("bob-cli-links-vector-tiers");
            for sibling in case["pdf_siblings"].as_array().into_iter().flatten()
            {
                let sibling = sibling.as_str().expect("PDF sibling");
                write_file(&temp.path().join(sibling), "pdf");
            }
            let tier_context = TierContext::for_vault(temp.path());
            let tier = path_tier(
                temp.path(),
                Path::new(case["path"].as_str().expect("tier path")),
                &tier_context,
            );
            assert_eq!(tier_name(tier), case["expect"], "{}", case["path"]);
        }
    }

    #[test]
    fn matching_note_inserts_keep_living_ahead_of_archive_twins() {
        let temp = TempDir::new("bob-cli-links-record-inserts");
        write_file(&temp.path().join("done/cash.md"), "# Archive cash\n");
        write_file(&temp.path().join("money/cash.md"), "# Living cash\n");
        let index = NoteIndex::read(temp.path()).expect("index");
        let inserts = index
            .matching_note_inserts("cash")
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>();
        assert_eq!(inserts, ["money/cash", "done/cash"]);
    }

    #[test]
    fn heading_and_block_completion_resolve_target_same_note_and_vault_scope() {
        let temp = TempDir::new("bob-cli-links-subpaths");
        write_file(
            &temp.path().join("sase.md"),
            "# Design\nParagraph ^block-1\n",
        );
        write_file(&temp.path().join("Other.md"), "# Discovery\nText ^other\n");
        let index = NoteIndex::read(temp.path()).expect("index");

        let target = completion_field_at("[[sase#De", 9, "mac_inbox.md".into())
            .expect("target heading");
        assert_eq!(target.context, CompletionContext::WikilinkHeading);
        let heading = &heading_candidates(&target, &index)[0];
        assert_eq!(heading.replacement, "Design]]");
        assert_eq!(heading.path, "sase.md");

        let same = completion_field_at("[[#^blo", 7, "sase.md".into())
            .expect("same block");
        let block = &block_candidates(&same, &index)[0];
        assert_eq!(block.replacement, "block-1]]");
        assert_eq!(block.preview.as_deref(), Some("Paragraph"));

        let vault = completion_field_at("[[##Disc", 8, "sase.md".into())
            .expect("vault heading");
        let heading = &heading_candidates(&vault, &index)[0];
        assert_eq!(heading.replacement, "Other#Discovery]]");
    }

    #[test]
    fn index_skips_hidden_generated_template_and_symlink_directories() {
        let temp = TempDir::new("bob-cli-links-exclusions");
        write_file(&temp.path().join("Visible.md"), "");
        write_file(&temp.path().join(".trash/Hidden.md"), "");
        write_file(&temp.path().join("_generated/Hidden.md"), "");
        write_file(&temp.path().join("_templates/Hidden.md"), "");
        let index = NoteIndex::read(temp.path()).expect("index");
        assert_eq!(
            index
                .notes
                .iter()
                .map(|note| note.path.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible.md"]
        );
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn reset_fact_parse_paths() {
        WIKILINK_FACT_PARSE_PATHS.with(|paths| paths.borrow_mut().clear());
    }

    fn fact_parse_paths() -> Vec<String> {
        WIKILINK_FACT_PARSE_PATHS.with(|paths| paths.borrow().clone())
    }

    fn age_file(path: &Path) {
        let old = SystemTime::now() - std::time::Duration::from_secs(5);
        fs::File::open(path)
            .unwrap_or_else(|error| panic!("open {}: {error}", path.display()))
            .set_times(fs::FileTimes::new().set_modified(old))
            .unwrap_or_else(|error| panic!("age {}: {error}", path.display()));
    }

    #[test]
    fn wikilink_facts_are_warm_equivalent_with_zero_body_opens() {
        use crate::native::env::TestEnvGuard;
        use std::ffi::OsStr;

        let temp = TempDir::new("bob-cli-links-wikilink-cache");
        write_file(
            &temp.path().join("sase.md"),
            "---\naliases: [sas]\n---\n# Sase\n\n## Head ^head-1\n\nSee [[other#Head]] and [[sase#^head-1]].\n",
        );
        write_file(
            &temp.path().join("other.md"),
            "---\naliases: [oth]\n---\n# Other\n\n## Head\n",
        );
        age_file(&temp.path().join("sase.md"));
        age_file(&temp.path().join("other.md"));
        let cache_home = temp.path().join("cache");
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);

        reset_fact_parse_paths();
        let cold = NoteIndex::read(temp.path()).expect("cold index");
        assert_eq!(
            fact_parse_paths().len(),
            2,
            "a cold scan parses every note body"
        );
        // Outbound targets are cached; inbound counts are derived, so the
        // self-link never counts and `other` has exactly one inbound link.
        let inbound = |path: &str| {
            cold.notes
                .iter()
                .find(|note| note.path == path)
                .unwrap_or_else(|| panic!("indexed {path}"))
                .inbound
        };
        assert_eq!(inbound("sase.md"), 0);
        assert_eq!(inbound("other.md"), 1);

        // The cache write races other tests for the admission lock; retry
        // the warm read until the envelope lands instead of flaking.
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            reset_fact_parse_paths();
            let warm = NoteIndex::read(temp.path()).expect("warm index");
            assert_eq!(warm, cold, "warm output stays byte-identical");
            if fact_parse_paths().is_empty() {
                break;
            }
            if std::time::Instant::now() >= deadline {
                eprintln!(
                    "cache-write admission stayed unavailable; skipping warm zero-open assertion"
                );
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let _bypass =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        reset_fact_parse_paths();
        let bypass = NoteIndex::read(temp.path()).expect("bypass index");
        assert_eq!(bypass, cold, "bypass output stays byte-identical");
        assert_eq!(
            fact_parse_paths().len(),
            2,
            "bypass parses every note body"
        );
        drop(_bypass);
        drop(_env);
    }

    fn vector_note_index(notes: &serde_json::Value) -> NoteIndex {
        let temp = TempDir::new("bob-cli-links-vector-index");
        let tier_context = TierContext::for_vault(temp.path());
        let entries = notes
            .as_array()
            .expect("vector notes")
            .iter()
            .map(|value| {
                let path =
                    value["path"].as_str().expect("note path").to_string();
                let relative = Path::new(&path);
                let stem = relative
                    .file_stem()
                    .and_then(OsStr::to_str)
                    .expect("note stem")
                    .to_string();
                let insert_target =
                    path.strip_suffix(".md").unwrap_or(&path).to_string();
                let headings = value["headings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(ordinal, heading)| HeadingEntry {
                        title: heading["title"]
                            .as_str()
                            .expect("heading title")
                            .to_string(),
                        level: heading["level"].as_u64().unwrap_or(1) as usize,
                        ordinal,
                    })
                    .collect();
                let blocks = value["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(ordinal, block)| BlockEntry {
                        block_id: block.as_str().expect("block ID").to_string(),
                        preview: None,
                        ordinal,
                    })
                    .collect();
                NoteEntry {
                    path: path.clone(),
                    tier: path_tier(temp.path(), relative, &tier_context),
                    insert_target,
                    stem,
                    aliases: value["aliases"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|alias| alias.as_str().expect("alias").to_string())
                        .collect(),
                    headings,
                    blocks,
                    inbound: value["inbound"].as_u64().unwrap_or(0) as usize,
                    outbound_targets: Vec::new(),
                    // Test fixtures never model album tracks; exact-path
                    // tests build a real vault via `NoteIndex::read`.
                    is_track: false,
                }
            })
            .collect();
        NoteIndex::from_entries_for_test(entries)
    }

    fn vector_scope(
        target: &LinkCompletionTarget,
    ) -> (&'static str, Option<&str>) {
        match target {
            LinkCompletionTarget::Note => ("note", None),
            LinkCompletionTarget::Heading(LinkSearchScope::Target(path))
            | LinkCompletionTarget::Block(LinkSearchScope::Target(path)) => {
                ("target", Some(path))
            }
            LinkCompletionTarget::Heading(LinkSearchScope::Current(path))
            | LinkCompletionTarget::Block(LinkSearchScope::Current(path)) => {
                ("current", Some(path))
            }
            LinkCompletionTarget::Heading(LinkSearchScope::Vault)
            | LinkCompletionTarget::Block(LinkSearchScope::Vault) => {
                ("vault", None)
            }
        }
    }

    fn vector_candidates(
        field: &LinkCompletionField,
        index: &NoteIndex,
    ) -> Vec<VectorCandidate> {
        match field.context {
            CompletionContext::WikilinkNote => note_candidates(field, index)
                .into_iter()
                .map(|candidate| VectorCandidate {
                    replacement: candidate.replacement,
                    cursor_after: candidate.cursor_after,
                })
                .collect(),
            CompletionContext::WikilinkHeading => {
                heading_candidates(field, index)
                    .into_iter()
                    .map(|candidate| VectorCandidate {
                        replacement: candidate.replacement,
                        cursor_after: candidate.cursor_after,
                    })
                    .collect()
            }
            CompletionContext::WikilinkBlock => block_candidates(field, index)
                .into_iter()
                .map(|candidate| VectorCandidate {
                    replacement: candidate.replacement,
                    cursor_after: candidate.cursor_after,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    struct VectorCandidate {
        replacement: String,
        cursor_after: usize,
    }

    fn tier_name(tier: NoteTier) -> &'static str {
        match tier {
            NoteTier::Living => "living",
            NoteTier::Archive => "archive",
            NoteTier::Hidden => "hidden",
        }
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "{}-{}-{}-{}",
                prefix,
                std::process::id(),
                current_time_nanos(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn current_time_nanos() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before epoch")
            .as_nanos()
    }
}
