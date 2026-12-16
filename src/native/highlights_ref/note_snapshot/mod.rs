//! Engine-neutral note snapshot model and projected-Markdown contract.
//!
//! Parsing keeps source metadata separate from the view. Resolution and syntax
//! projection feed the one-level transclusion assembler; the Bob layer can then
//! finalize `anchors`, and this module's serializer is the only producer of projected
//! Markdown.

pub(crate) mod assets;
pub(crate) mod fonts;
mod plan;
pub(crate) mod profile;

pub(crate) mod album;
pub(crate) mod album_bundle;
pub(crate) mod album_projection;
mod bob;
mod classify;
mod obsidian;
mod resolve;
mod serialize;
pub(crate) mod source_set;
mod transclusion;
mod view;
mod visibility;

#[cfg(test)]
pub(crate) mod tests;

// These crate-visible exports are the integration seam for later snapshot phases;
// their production callers are intentionally added by the create-wiring phase.
#[allow(unused_imports)]
pub(crate) use album::{
    edition_digest, edition_dry_run_omitted, edition_masthead_omitted,
};
#[allow(unused_imports)]
pub(crate) use album_bundle::{
    album_family_digest, resolve_subject, target_sources, SnapshotSubject,
};
#[allow(unused_imports)]
pub(crate) use bob::{apply_bob_task_rows, BobTaskContext};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use classify::CountingLoader;
#[allow(unused_imports)]
pub(crate) use classify::{
    classify_member_note, classify_note_kind, classify_target, default_parent,
    sha256_hex, source_identity, vault_member_relative, ClassifiedNote,
    ClassifyError, ContentRole, DefaultParent, FilesystemSourceLoader,
    NoteKind, SnapshotTarget, SourceFile, SourceLoader, SourceRead,
    SourceReadError, SourceStore,
};
#[allow(unused_imports)]
pub(crate) use obsidian::{
    project_obsidian_syntax, status_for_symbol, PendingEmbed, SnapshotSettings,
    SyntaxProjection, TitleCandidate,
};
#[cfg(test)]
pub(crate) use plan::plan_projection;
pub(crate) use plan::{plan_snapshot, SnapshotPlan};
#[allow(unused_imports)]
pub(crate) use resolve::{
    build_fragment_index, classify_error_from_resolve, normalize_heading_key,
    obsidian_uri, obsidian_uri_with_fragment, parse_attachment_target,
    parse_link_target, percent_encode, render_uri_template,
    resolve_uri_template, width_hint_to_percent, AttachmentIndex,
    AttachmentResolutionError, FragmentIndex, FragmentKind, FragmentLookup,
    FragmentSpan, LinkFragment, NoteResolveError, ParsedAttachmentTarget,
    ParsedLinkTarget, ResolvedAttachment, ResolvedNote, VaultNotes,
    DEFAULT_OBSIDIAN_URI_TEMPLATE, SNAPSHOT_TEXT_WIDTH_PX,
};
#[allow(unused_imports)]
pub(crate) use serialize::serialize_projected_markdown;
#[allow(unused_imports)]
pub(crate) use source_set::{
    capture_source_set, printed_source_set, verify_album_rendered_from,
    verify_note_rendered_from, verify_rendered_from, AttachmentDigest,
    DigestScheme, RenderedFromError, SourceSet, SourceSetError,
};
#[allow(unused_imports)]
pub(crate) use transclusion::{
    project_bob_snapshot, project_edition_body, project_snapshot,
    project_snapshot_from_syntax, EditionBodyProjection, SnapshotProjection,
    SnapshotProjectionOptions,
};
#[allow(unused_imports)]
pub(crate) use view::{
    AnchorIdentity, AnchorKind, AssetMediaKind, Block, Chip, ChipKind,
    EditionField, EditionGroup, EditionKind, EditionRecord, EditionSource,
    EditionView, HeadingClass, HeadingLevel, Inline, LinkTarget, ListItem,
    ListKind, ParsedSource, ParsedTaskLine, SnapshotAnchor, SnapshotAsset,
    SnapshotHeading, SnapshotLinkCounts, SnapshotMasthead, SnapshotSection,
    SnapshotSummary, SnapshotTask, SnapshotTaskStatus, SnapshotView,
    SnapshotWarning, SnapshotWarningKind, SourceExtent, SourceFrontmatter,
    SourceIdentity, SourceIndentation, SourceLocation, StatusCount, TaskSource,
};
