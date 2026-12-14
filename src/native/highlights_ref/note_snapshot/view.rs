//! Structured snapshot view and lossless source records.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use serde_yaml::Value as YamlValue;
use sha2::{Digest, Sha256};

/// Stable identity for one note in the vault. Routes are display/resolution names;
/// the canonical path is the identity used to distinguish notes with equal titles.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct SourceIdentity {
    pub canonical_path: PathBuf,
    pub vault_relative_path: String,
    pub route: String,
}

/// A source range with byte offsets and one-based, inclusive line numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SourceExtent {
    pub byte_start: usize,
    pub byte_end: usize,
    pub first_line: usize,
    pub last_line: usize,
}

/// Parsed frontmatter remains available to the later Bob layer without reparsing the
/// serializer's output or discarding fields the current projection does not use.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SourceFrontmatter {
    pub extent: SourceExtent,
    pub raw_yaml: String,
    pub metadata: YamlValue,
}

/// Indentation is retained both literally and as a parser-computed display column.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SourceIndentation {
    pub prefix: String,
    pub columns: usize,
}

/// Raw task data for the Bob layer. `body` is copied byte-for-byte from after the
/// checkbox marker through the end of its source line, including fields, tags, and a
/// trailing block ID. `raw_line` also retains the list marker and indentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ParsedTaskLine {
    pub raw_line: String,
    pub body: String,
    pub extent: SourceExtent,
    pub indentation: SourceIndentation,
    pub block_id: Option<String>,
}

/// Immutable source bytes plus parsed metadata. The digest is computed from the same
/// byte slice retained here, so readers can share one consistent source snapshot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedSource {
    pub identity: SourceIdentity,
    pub raw_bytes: Arc<[u8]>,
    pub sha256: String,
    pub frontmatter: Option<SourceFrontmatter>,
    pub task_lines: Vec<ParsedTaskLine>,
}

impl ParsedSource {
    pub(crate) fn from_bytes(
        identity: SourceIdentity,
        raw_bytes: impl Into<Arc<[u8]>>,
        frontmatter: Option<SourceFrontmatter>,
        task_lines: Vec<ParsedTaskLine>,
    ) -> Self {
        let raw_bytes = raw_bytes.into();
        let sha256 = hex::encode(Sha256::digest(&raw_bytes));
        Self {
            identity,
            raw_bytes,
            sha256,
            frontmatter,
            task_lines,
        }
    }
}

/// The identity of a source-local heading or block anchor.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum AnchorKind {
    Heading,
    Block,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct AnchorIdentity {
    pub source: SourceIdentity,
    pub kind: AnchorKind,
    pub fragment: String,
}

/// A final, emitted anchor. `SnapshotView::anchors` is the authoritative visible set
/// consulted by internal-link serialization after the Bob layer filters the view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotAnchor {
    pub identity: AnchorIdentity,
    pub id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HeadingLevel {
    H1,
    H2,
    H3,
}

impl HeadingLevel {
    pub(crate) const fn marker(self) -> &'static str {
        match self {
            Self::H1 => "#",
            Self::H2 => "##",
            Self::H3 => "###",
        }
    }

    /// One step below this heading, capped at [`Self::H3`].
    pub(crate) const fn deeper(self) -> Self {
        match self {
            Self::H1 => Self::H2,
            Self::H2 | Self::H3 => Self::H3,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HeadingClass {
    Normal,
    Lane,
    Appendix,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotHeading {
    pub level: HeadingLevel,
    pub content: Vec<Inline>,
    pub class: HeadingClass,
    pub anchor: SnapshotAnchor,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum SnapshotTaskStatus {
    Open,
    Next,
    Wip,
    Blocked,
    /// Date-only `[?]` tickler, shown in the compact Scheduled lane.
    /// The drawn glyph stays the blocked mark; the masthead counts this
    /// separately from dependency-blocked Waiting on rows.
    Scheduled,
    Done,
    Canceled,
}

impl SnapshotTaskStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Next => "next",
            Self::Wip => "wip",
            Self::Blocked => "blocked",
            Self::Scheduled => "scheduled",
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StatusCount {
    pub status: SnapshotTaskStatus,
    pub count: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LinkTarget {
    /// A normal URL, including a mailto or other external URI.
    Url(String),
    /// A note fragment represented structurally until the visible-anchor set is final.
    Internal(AnchorIdentity),
    /// An internal link inside one emitted transclusion occurrence. The source identity
    /// remains stable while the presentation ID distinguishes repeated inclusions.
    ScopedInternal {
        identity: AnchorIdentity,
        presentation_id: String,
    },
    /// An Obsidian URI used when a target is outside the projected slice.
    ObsidianUri(String),
}

/// Inline content stays structured until the final CommonMark serialization pass.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Inline {
    Text(String),
    /// An emitted source-local anchor attached to its actual content node.
    Anchor(SnapshotAnchor),
    Link {
        label: Vec<Inline>,
        target: LinkTarget,
    },
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    /// An image resolved through the shared asset index, including its width hint.
    Image {
        asset_id: String,
        alt: String,
        width_percent: Option<u8>,
    },
    /// A block-level image or note embed that appeared inline in source text.
    /// The transclusion pass replaces note-embed placeholders with their expanded
    /// block or their readable fallback while preserving surrounding inline order.
    EmbeddedBlock(Box<Block>),
    Chip(Chip),
    Muted(Vec<Inline>),
    /// A fixed-class span carrying plain-text edition chrome: a group lede,
    /// the Contents rule, or a Contents abstract. Renders `[text]{.class}`;
    /// user text stays AST so the Lua filter keeps it out of TeX arguments.
    Span {
        class: SpanClass,
        content: Vec<Inline>,
    },
    /// A Markdown footnote reference (`[^label]`). Serializes unescaped so
    /// pandoc emits a real footnote marker.
    FootnoteRef {
        label: String,
    },
    /// An inline Markdown footnote (`^[…]`).
    FootnoteInline {
        content: Vec<Inline>,
    },
    Break,
}

/// The closed set of edition-chrome span classes from the projected-Markdown
/// contract. Plain text in, fixed wrapper out: never a TeX argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpanClass {
    /// Group lede under an edition heading: `[text]{.bob-lede}`.
    Lede,
    /// Group field rule above Contents: `[text]{.bob-contents-rule}`.
    ContentsRule,
    /// Described group abstract inside Contents: `[text]{.bob-contents-lede}`.
    ContentsLede,
}

impl SpanClass {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Lede => "bob-lede",
            Self::ContentsRule => "bob-contents-rule",
            Self::ContentsLede => "bob-contents-lede",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChipKind {
    Normal,
    Accent,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Chip {
    pub content: Vec<Inline>,
    pub kind: ChipKind,
    pub target: Option<LinkTarget>,
    /// Ancestor labels for a nested choice, rendered as `.bob-crumb`.
    pub crumbs: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ListKind {
    Unordered,
    Ordered { start: u64 },
}

/// Source-local attribution for one task or list row. The Bob layer reads
/// `effective_line` with the shared parsers (never rendered text), so rows without
/// block IDs, with identical text, or inside repeated transclusions keep
/// their actual source. `raw_line` retains the original bytes for diagnostics
/// and identity. Each transclusion occurrence carries its own copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TaskSource {
    pub source: SourceIdentity,
    /// One-based source line number.
    pub line: usize,
    /// The full original source line, indentation and marker included.
    pub raw_line: String,
    /// Comment-stripped effective spelling from the syntax layer, including
    /// blockquote/callout prefix handling. Bob semantic readers must use
    /// this; `raw_line` stays for diagnostics and identity.
    pub effective_line: String,
}

impl TaskSource {
    pub(crate) fn semantic_line(&self) -> &str {
        if self.effective_line.is_empty() {
            self.raw_line.as_str()
        } else {
            self.effective_line.as_str()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListItem {
    pub content: Vec<Inline>,
    pub children: Vec<Block>,
    pub source: Option<TaskSource>,
}

/// Body blocks supported by the shared projection contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Block {
    Paragraph(Vec<Inline>),
    Heading(SnapshotHeading),
    /// A record-body heading rendered as a micro-kicker with a namespaced
    /// source anchor rather than as an outline heading.
    MicroHeading {
        anchor: SnapshotAnchor,
        content: Vec<Inline>,
    },
    List {
        kind: ListKind,
        items: Vec<ListItem>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
    Task(SnapshotTask),
    LabeledRow {
        label: Vec<Inline>,
        items: Vec<Vec<Inline>>,
    },
    LogRow {
        label: Vec<Inline>,
        date: Option<Vec<Inline>>,
        content: Vec<Inline>,
        older_count: Option<u64>,
    },
    Image {
        asset_id: String,
        alt: String,
        width_percent: Option<u8>,
    },
    MissingImage {
        label: Vec<Inline>,
    },
    Embed {
        source: String,
        blocks: Vec<Block>,
    },
    LiveQuery {
        blocks: Vec<Block>,
    },
    Callout {
        kind: String,
        title: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    Compact {
        blocks: Vec<Block>,
    },
    EmptyState(Vec<Inline>),
    /// A Markdown footnote definition (`[^label]: …`). Consecutive
    /// definitions stay separate blocks so they do not merge into one
    /// run-on paragraph.
    FootnoteDef {
        label: String,
        content: Vec<Inline>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotTask {
    pub status: SnapshotTaskStatus,
    pub content: Vec<Inline>,
    pub chips: Vec<Chip>,
    pub anchor: Option<SnapshotAnchor>,
    pub children: Vec<Block>,
    /// Source-local attribution for Bob-layer field/relationship parsing.
    /// `None` only for tasks built synthetically in tests or by callers
    /// that bypass the Obsidian projector.
    pub source: Option<TaskSource>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AssetMediaKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
    Other,
    Missing,
}

/// Resolved asset provenance retained for a later render-scratch copy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotAsset {
    pub id: String,
    pub canonical_source_path: PathBuf,
    pub vault_relative_path: PathBuf,
    pub relative_path: PathBuf,
    pub media_kind: AssetMediaKind,
    pub missing_label: Option<String>,
    pub width_px_hint: Option<u32>,
    pub width_percent: Option<u8>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SnapshotLinkCounts {
    pub resolved: u64,
    pub unresolved: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SnapshotSummary {
    pub sections: u64,
    pub task_counts: BTreeMap<SnapshotTaskStatus, u64>,
    pub links: SnapshotLinkCounts,
    pub assets: u64,
    pub missing_images: u64,
    pub transclusions: u64,
    pub guarded_omissions: u64,
    /// Bob-layer counters remain available without defining their filtering policy here.
    pub omitted_closed_tasks: u64,
    pub omitted_self_snapshot_tasks: u64,
    pub omitted_sections: u64,
    pub schedule_logs: u64,
    pub work_logs: u64,
    pub rotten_logs: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SnapshotWarningKind {
    ReadFailure,
    UnresolvedLink,
    AmbiguousLink,
    MissingFragment,
    AmbiguousFragment,
    MissingImage,
    AmbiguousImage,
    UnknownTaskStatus,
    NestedTransclusion,
    CyclicTransclusion,
    OversizedTransclusion,
    InvalidSource,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SourceLocation {
    pub source: SourceIdentity,
    pub line: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotWarning {
    pub kind: SnapshotWarningKind,
    pub origin: Option<SourceLocation>,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotMasthead {
    /// PDF identity title. It is plain text, not Markdown.
    pub title: String,
    pub kicker: Vec<Inline>,
    pub display_title: Vec<Inline>,
    pub dek: Option<Vec<Inline>>,
    pub meta: Vec<Vec<Inline>>,
    pub stats: Vec<StatusCount>,
    pub omitted: Option<Vec<Inline>>,
    pub snapshot_line: Vec<Inline>,
    pub footer: Vec<Inline>,
    pub glyph_table: String,
    pub return_links: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotSection {
    pub source: SourceIdentity,
    pub heading: SnapshotHeading,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotView {
    pub source: SourceIdentity,
    pub masthead: SnapshotMasthead,
    /// Root prose and blocks before the first retained section heading. Bob
    /// snapshots serialize this immediately after the masthead; ordinary
    /// Obsidian projections keep using their existing synthetic Content section.
    pub preamble: Vec<Block>,
    pub sections: Vec<SnapshotSection>,
    pub closed: Option<SnapshotSection>,
    pub assets: Vec<SnapshotAsset>,
    pub summary: SnapshotSummary,
    pub warnings: Vec<SnapshotWarning>,
    /// Structured album/record edition content. Ordinary note snapshots leave
    /// this unset and keep using `preamble` and `sections`.
    pub edition: Option<EditionView>,
    /// Final anchors visible in the serialized document. Bob-layer filtering updates
    /// this set before serialization; absent internal targets become plain labels.
    pub anchors: Vec<SnapshotAnchor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EditionKind {
    Album,
    Record,
    Track,
}

impl EditionKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Record => "record",
            Self::Track => "track",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EditionSource {
    pub route: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EditionView {
    pub kind: EditionKind,
    pub digest: String,
    /// Number of cards visible in this particular edition (one for a record
    /// edition, or the selected album members after group filtering).
    pub members: usize,
    pub sources: Vec<EditionSource>,
    pub intro: Vec<Block>,
    pub contents: bool,
    pub grouped: bool,
    pub groups: Vec<EditionGroup>,
    pub records: Vec<EditionRecord>,
    /// Track editions print the selected track's own records before its
    /// subtrack groups. Album editions leave this empty.
    pub root_records: Vec<usize>,
    pub empty_groups: Option<String>,
    /// Group field rule printed above Contents, when the grouping field is
    /// described. Album editions with Contents only.
    pub contents_rule: Option<String>,
    /// Key entries printed after Contents, in schema order. Empty when no
    /// printed card carries a described chip and no field rule applies.
    pub key: Vec<KeyField>,
    /// In a record edition, the one visible record index.
    pub record_index: Option<usize>,
}

/// One print Key entry: a Choices field whose meaning a reader needs.
/// Only fields with a rule, or with a described value on a printed card,
/// appear; rows name only described values the reader will meet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KeyField {
    pub label: String,
    pub rule: Option<String>,
    pub rows: Vec<KeyRow>,
}

/// One Key row: the card chip (crumbs included) plus its description.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KeyRow {
    pub value: String,
    pub label: String,
    pub crumbs: Vec<String>,
    pub description: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EditionGroup {
    pub label: String,
    pub value: String,
    pub anchor: SnapshotAnchor,
    pub kicker: String,
    pub depth: usize,
    /// Inclusive printed-record count of this group's subtree.
    pub count: usize,
    /// Ancestor group labels, root first.
    pub ancestors: Vec<String>,
    pub records: Vec<usize>,
    pub children: Vec<EditionGroup>,
    /// Effective plain-text choice description for the group heading lede.
    pub description: Option<String>,
    /// Page-local display token for a numbered track edition. Absent on
    /// albums, records, unnumbered tracks, lede entries, and past-H6 rows.
    pub section_number: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EditionRecord {
    pub route: String,
    pub title: String,
    /// Page-local display token for a numbered track edition. Absent on
    /// albums, record editions, unnumbered tracks, parent ledes, and
    /// past-H6 rows.
    pub section_number: Option<String>,
    pub anchor: SnapshotAnchor,
    pub row: bool,
    pub subgroup: Option<String>,
    pub meta: Vec<Inline>,
    pub fields: Vec<EditionField>,
    pub body: Vec<Block>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EditionField {
    pub label: String,
    pub content: Vec<Inline>,
    pub missing: bool,
}
