//! One-level, source-aware note transclusion assembly.
//!
//! The syntax projector owns Obsidian parsing. This module selects cached source
//! extents, projects each included slice with the same rules, namespaces its anchors,
//! and leaves every nested request as a readable Obsidian link.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use super::{
    bob::{
        apply_bob_task_rows, apply_scheduled_lanes, take_project_outcome,
        BobTaskContext, LaneScope, ProjectOutcome,
    },
    classify::{
        source_identity, ClassifiedNote, ContentRole, NoteKind, SourceLoader,
        SourceRead, SourceStore,
    },
    obsidian::{
        project_obsidian_syntax, project_obsidian_syntax_as,
        project_obsidian_syntax_selection, replace_wikilinks_for_excerpt,
        PendingEmbed, SnapshotSettings, SyntaxProjection, TitleCandidate,
    },
    resolve::{
        build_fragment_index, obsidian_uri_with_fragment, AttachmentIndex,
        FragmentIndex, FragmentLookup, LinkFragment,
    },
    view::{
        AnchorIdentity, AnchorKind, Block, Chip, ChipKind, HeadingClass,
        HeadingLevel, Inline, LinkTarget, ListItem, ParsedSource,
        SnapshotAnchor, SnapshotAsset, SnapshotHeading, SnapshotMasthead,
        SnapshotSection, SnapshotSummary, SnapshotTaskStatus, SnapshotView,
        SnapshotWarning, SnapshotWarningKind, SourceFrontmatter,
        SourceIdentity, SourceLocation, StatusCount,
    },
    visibility::{apply_bob_visibility, BobVisibilityContext},
};
use crate::native::{
    capture::{parse_managed_task_log_marker, ManagedTaskLogKind},
    markdown::strictly_closed_frontmatter_end,
};
use crate::native::{
    projects::ProjectStatus,
    task_status_groups::{is_badge_row, TITLE_CLOSED},
};
use serde_yaml::Value as YamlValue;

const MAX_TRANSCLUSION_BYTES: usize = 64 * 1024;
const MAX_TRANSCLUSION_LINES: usize = 1_500;

/// Caller-owned, deterministic metadata for one snapshot projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SnapshotProjectionOptions {
    /// Caller-selected PDF identity and visible title, plus render metadata
    /// such as the glyph table and return-link policy. Bob assembly keeps the
    /// identity title (`masthead.title`) distinct from `display_title`.
    pub masthead: SnapshotMasthead,
    /// Caller-selected snapshot day for Bob date chips. Callers compute it
    /// with the existing `env::current_datetime()`/`BOB_NOW` path; tests
    /// pass explicit dates.
    pub snapshot_date: chrono::NaiveDate,
    /// When true, restore done/canceled tasks in a compact appendix with
    /// full managed logs. Reading mode (`false`) omits those subtrees and
    /// condenses logs on the tasks that remain.
    pub include_closed: bool,
    /// Anchor ID of the exact source H1 consumed by the caller's title
    /// selection. Only this heading is removed from a Bob document.
    pub consumed_title_heading: Option<String>,
}

/// The structured view plus lossless root-source data needed by the later Bob layer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SnapshotProjection {
    pub view: SnapshotView,
    pub parsed_source: ParsedSource,
    pub title_candidate: Option<TitleCandidate>,
}

/// One projected edition body, retaining the normal Obsidian semantics and
/// one-level embed expansion while allowing the album assembler to choose its
/// surrounding card structure.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EditionBodyProjection {
    pub blocks: Vec<Block>,
    pub anchors: Vec<SnapshotAnchor>,
    pub assets: Vec<SnapshotAsset>,
    pub summary: SnapshotSummary,
    pub warnings: Vec<SnapshotWarning>,
}

pub(crate) fn project_edition_body<L: SourceLoader>(
    store: &mut SourceStore<L>,
    attachments: &mut AttachmentIndex,
    identity: &SourceIdentity,
    full_source: &[u8],
    selected_text: &str,
    settings: &SnapshotSettings,
) -> Result<EditionBodyProjection, String> {
    let syntax = project_obsidian_syntax_selection(
        store,
        attachments,
        identity,
        full_source,
        selected_text,
        1,
        settings,
    )?;
    let SyntaxProjection {
        mut blocks,
        pending_embeds,
        warnings,
        anchors,
        assets,
        links_resolved,
        links_unresolved,
        ..
    } = syntax;
    let mut expander =
        Expander::new(store, attachments, settings, identity.clone(), anchors);
    expander.warnings = warnings;
    expander.asset_paths.extend(
        assets
            .iter()
            .map(|asset| asset.canonical_source_path.clone()),
    );
    expander.assets = assets;
    expander.summary.links.resolved = links_resolved;
    expander.summary.links.unresolved = links_unresolved;
    let mut request_index = 0;
    expander.expand_blocks(
        &mut blocks,
        &pending_embeds,
        identity,
        &mut request_index,
        true,
    );
    let mut anchors = Vec::new();
    collect_block_anchors(&blocks, &mut anchors);
    expander.summary.assets = unique_asset_count(&expander.assets) as u64;
    expander.summary.missing_images = expander
        .warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.kind,
                SnapshotWarningKind::MissingImage
                    | SnapshotWarningKind::AmbiguousImage
            )
        })
        .count() as u64;
    Ok(EditionBodyProjection {
        blocks,
        anchors,
        assets: expander.assets,
        summary: expander.summary,
        warnings: expander.warnings,
    })
}

/// Project a classified note with one shared source cache and attachment index.
///
/// The returned source record is the exact cached root byte slice used for its digest;
/// consumers can parse Bob fields and finalize `view.anchors` without reopening it.
pub(crate) fn project_snapshot<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    settings: &SnapshotSettings,
    options: SnapshotProjectionOptions,
) -> Result<SnapshotProjection, String> {
    let mut attachments =
        AttachmentIndex::new(store.vault_root().to_path_buf());
    let syntax = project_obsidian_syntax(
        store,
        &mut attachments,
        &note.identity,
        settings,
    )?;
    project_snapshot_from_syntax(
        store,
        note,
        settings,
        options,
        attachments,
        syntax,
    )
}

/// Assemble one already-parsed syntax projection. Create-wiring uses this
/// seam to select the title from the exact `TitleCandidate` and parsed
/// frontmatter before Bob finalizes the view, without rereading or parsing
/// the source a second time.
pub(crate) fn project_snapshot_from_syntax<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    settings: &SnapshotSettings,
    options: SnapshotProjectionOptions,
    mut attachments: AttachmentIndex,
    syntax: SyntaxProjection,
) -> Result<SnapshotProjection, String> {
    let SyntaxProjection {
        parsed,
        mut blocks,
        pending_embeds,
        warnings,
        anchors,
        title_candidate,
        assets,
        links_resolved,
        links_unresolved,
    } = syntax;

    let mut expander = Expander::new(
        store,
        &mut attachments,
        settings,
        note.identity.clone(),
        anchors,
    );
    expander.warnings = warnings;
    expander.asset_paths.extend(
        assets
            .iter()
            .map(|asset| asset.canonical_source_path.clone()),
    );
    expander.assets = assets;
    expander.summary.links.resolved = links_resolved;
    expander.summary.links.unresolved = links_unresolved;
    let mut request_index = 0;
    expander.expand_blocks(
        &mut blocks,
        &pending_embeds,
        &note.identity,
        &mut request_index,
        true,
    );

    let is_bob = matches!(
        note.kind,
        NoteKind::Area | NoteKind::Project | NoteKind::TerminalProject
    );
    let (mut preamble, mut sections, synthetic_anchor) = if is_bob {
        let (preamble, sections) = sectionize_bob_root(
            &note.identity,
            blocks,
            options.consumed_title_heading.as_deref(),
        );
        (preamble, sections, None)
    } else {
        let blocks = if let Some(selected) =
            options.consumed_title_heading.as_deref()
        {
            blocks
                .into_iter()
                .filter(|block| {
                    !matches!(
                        block,
                        Block::Heading(heading)
                            if heading.level == HeadingLevel::H1
                                && heading.anchor.identity.source == note.identity
                                && heading.anchor.id == selected
                    )
                })
                .collect()
        } else {
            blocks
        };
        let (sections, synthetic_anchor) =
            sectionize_root(&note.identity, blocks, &expander.used_anchor_ids);
        if note.kind == NoteKind::Prose {
            peel_prose_content_heading(sections, synthetic_anchor)
        } else {
            (Vec::new(), sections, synthetic_anchor)
        }
    };
    // Bob content policy follows the root's area/project kind, including
    // terminal projects; ordinary notes keep the plain Obsidian projection.
    // The host policy covers transcluded tasks while each occurrence keeps
    // its actual source identity. Logs, closed-task omission, and
    // self-snapshot filtering rebuild the visible anchor set from the
    // surviving body plus any appendix.
    let mut closed = None;
    let mut bob_omitted_closed = 0;
    let mut bob_omitted_self = 0;
    let mut bob_omitted_sections = 0;
    let mut bob_masthead = options.masthead.clone();
    let mut bob_outcome = None;
    if is_bob {
        let context = BobTaskContext {
            snapshot_date: options.snapshot_date,
        };
        apply_bob_task_rows(&mut preamble, &context);
        for section in &mut sections {
            apply_bob_task_rows(&mut section.blocks, &context);
        }
        // Visibility treats preamble tasks by running the same pass over a
        // temporary section in document order, then the serializer places
        // surviving blocks directly below the masthead without a synthetic
        // Content heading. The preamble section is inserted first so
        // closed-task extraction preserves source order.
        let preamble_index = if preamble.is_empty() {
            None
        } else {
            sections.insert(
                0,
                preamble_section(
                    &note.identity,
                    std::mem::take(&mut preamble),
                    &expander.used_anchor_ids,
                ),
            );
            Some(0)
        };
        let outcome = apply_bob_visibility(
            &mut sections,
            expander.store,
            &note.identity,
            &BobVisibilityContext {
                snapshot_date: options.snapshot_date,
                include_closed: options.include_closed,
            },
        );
        if let Some(index) = preamble_index {
            preamble = std::mem::take(&mut sections[index].blocks);
            sections.remove(index);
        }
        if matches!(note.kind, NoteKind::Project | NoteKind::TerminalProject) {
            let mut project_outcome = take_project_outcome(
                &mut preamble,
                &mut sections,
                &note.identity,
            );
            if let Some(outcome) = &mut project_outcome
                && !outcome.history.is_empty()
            {
                sections.push(outcome_history_section(
                    &note.identity,
                    std::mem::take(&mut outcome.history),
                    &expander.used_anchor_ids,
                ));
            }
            bob_outcome = project_outcome;
        }
        apply_scheduled_lanes(
            &mut preamble,
            &mut sections,
            options.snapshot_date,
        );
        closed = outcome.closed;
        bob_omitted_closed = outcome.omitted_closed_tasks;
        bob_omitted_self = outcome.omitted_self_snapshot_tasks;
        expander.warnings.extend(outcome.warnings);

        bob_omitted_sections = finalize_bob_sections(
            &mut preamble,
            &mut sections,
            bob_omitted_closed,
            options.include_closed,
        );
    }
    if let Some(anchor) = synthetic_anchor {
        expander.used_anchor_ids.insert(anchor.id);
    }
    let mut anchors = Vec::new();
    collect_block_anchors(&preamble, &mut anchors);
    for section in &sections {
        collect_section_anchors(section, &mut anchors);
    }
    if let Some(closed_section) = &closed {
        collect_section_anchors(closed_section, &mut anchors);
    }
    let (bob_schedule_logs, bob_work_logs, bob_rotten_logs) =
        count_visible_log_entries(&preamble, &sections, closed.as_ref());
    let mut summary = expander.summary;
    summary.sections = sections.len() as u64;
    summary.assets = unique_asset_count(&expander.assets) as u64;
    summary.missing_images = expander
        .warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.kind,
                SnapshotWarningKind::MissingImage
                    | SnapshotWarningKind::AmbiguousImage
            )
        })
        .count() as u64;
    count_block_statuses(&preamble, &mut summary.task_counts);
    count_task_statuses(&sections, &mut summary.task_counts);
    if let Some(closed_section) = &closed {
        count_task_statuses(
            std::slice::from_ref(closed_section),
            &mut summary.task_counts,
        );
    }
    summary.omitted_closed_tasks = bob_omitted_closed;
    summary.omitted_self_snapshot_tasks = bob_omitted_self;
    summary.omitted_sections = summary
        .omitted_sections
        .saturating_add(bob_omitted_sections);
    summary.schedule_logs = bob_schedule_logs;
    summary.work_logs = bob_work_logs;
    summary.rotten_logs = bob_rotten_logs;
    if is_bob {
        compose_bob_masthead(
            &mut bob_masthead,
            &note.identity,
            &note.kind,
            parsed.frontmatter.as_ref(),
            bob_outcome.as_ref(),
            &summary,
            options.snapshot_date,
            options.include_closed,
            expander.store,
            settings,
        );
    }

    let view = SnapshotView {
        source: note.identity.clone(),
        masthead: bob_masthead,
        preamble,
        sections,
        closed,
        assets: expander.assets,
        summary,
        warnings: expander.warnings,
        edition: None,
        anchors,
    };
    Ok(SnapshotProjection {
        view,
        parsed_source: parsed,
        title_candidate,
    })
}

/// Bob-layer integration seam for create-wiring. The caller supplies the
/// selected identity/display titles, render metadata, explicit snapshot
/// date, closed-task mode, and (when selected) the exact H1 anchor to consume.
/// Area/project behavior is chosen from `note.kind`; ordinary notes retain
/// their existing Obsidian-only body projection. `view.summary` reports the
/// shown task counts, closed/self-snapshot omissions, surviving sections,
/// and schedule/work-log entry counts.
pub(crate) fn project_bob_snapshot<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    settings: &SnapshotSettings,
    options: SnapshotProjectionOptions,
) -> Result<SnapshotProjection, String> {
    project_snapshot(store, note, settings, options)
}

struct Expander<'a, L: SourceLoader> {
    store: &'a mut SourceStore<L>,
    attachments: &'a mut AttachmentIndex,
    settings: &'a SnapshotSettings,
    root: SourceIdentity,
    vault_root: PathBuf,
    vault_name: String,
    fragment_indexes: HashMap<PathBuf, FragmentIndex>,
    used_anchor_ids: BTreeSet<String>,
    warnings: Vec<SnapshotWarning>,
    assets: Vec<SnapshotAsset>,
    asset_paths: HashSet<PathBuf>,
    summary: SnapshotSummary,
    next_occurrence: u64,
}

impl<'a, L: SourceLoader> Expander<'a, L> {
    fn new(
        store: &'a mut SourceStore<L>,
        attachments: &'a mut AttachmentIndex,
        settings: &'a SnapshotSettings,
        root: SourceIdentity,
        root_anchors: Vec<SnapshotAnchor>,
    ) -> Self {
        let vault_root = store.vault_root().to_path_buf();
        let vault_name = store.vault_name().to_string();
        let used_anchor_ids =
            root_anchors.into_iter().map(|anchor| anchor.id).collect();
        Self {
            store,
            attachments,
            settings,
            root,
            vault_root,
            vault_name,
            fragment_indexes: HashMap::new(),
            used_anchor_ids,
            warnings: Vec::new(),
            assets: Vec::new(),
            asset_paths: HashSet::new(),
            summary: SnapshotSummary::default(),
            next_occurrence: 0,
        }
    }

    fn expand_blocks(
        &mut self,
        blocks: &mut Vec<Block>,
        requests: &[PendingEmbed],
        current_source: &SourceIdentity,
        request_index: &mut usize,
        may_expand: bool,
    ) {
        for block in blocks.iter_mut() {
            match block {
                Block::Embed { source, .. } => {
                    let request = requests.get(*request_index).cloned();
                    *request_index += 1;
                    match request {
                        Some(request) if may_expand => {
                            *block = self.expand_one(request, current_source);
                        }
                        Some(request) => {
                            *block =
                                self.nested_fallback(request, current_source);
                        }
                        None => {
                            self.warn(
                                SnapshotWarningKind::InvalidSource,
                                current_source,
                                None,
                                format!(
                                    "embed placeholder '{source}' has no resolved source record"
                                ),
                            );
                            *block = Block::Paragraph(vec![Inline::Text(
                                source.clone(),
                            )]);
                        }
                    }
                }
                Block::List { items, .. } => {
                    for item in items {
                        self.expand_inline_embeds(
                            &mut item.content,
                            requests,
                            current_source,
                            request_index,
                            may_expand,
                        );
                        self.expand_blocks(
                            &mut item.children,
                            requests,
                            current_source,
                            request_index,
                            may_expand,
                        );
                    }
                }
                Block::Task(task) => {
                    self.expand_inline_embeds(
                        &mut task.content,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                    for chip in &mut task.chips {
                        self.expand_inline_embeds(
                            &mut chip.content,
                            requests,
                            current_source,
                            request_index,
                            may_expand,
                        );
                    }
                    self.expand_blocks(
                        &mut task.children,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                }
                Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                    self.expand_inline_embeds(
                        inlines,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                }
                Block::Heading(heading) => self.expand_inline_embeds(
                    &mut heading.content,
                    requests,
                    current_source,
                    request_index,
                    may_expand,
                ),
                Block::LabeledRow { label, items } => {
                    self.expand_inline_embeds(
                        label,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                    for item in items {
                        self.expand_inline_embeds(
                            item,
                            requests,
                            current_source,
                            request_index,
                            may_expand,
                        );
                    }
                }
                Block::LogRow {
                    label,
                    date,
                    content,
                    ..
                } => {
                    self.expand_inline_embeds(
                        label,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                    if let Some(date) = date {
                        self.expand_inline_embeds(
                            date,
                            requests,
                            current_source,
                            request_index,
                            may_expand,
                        );
                    }
                    self.expand_inline_embeds(
                        content,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    );
                }
                Block::Callout { blocks, .. }
                | Block::Compact { blocks }
                | Block::LiveQuery { blocks } => self.expand_blocks(
                    blocks,
                    requests,
                    current_source,
                    request_index,
                    may_expand,
                ),
                _ => {}
            }
        }
    }

    fn expand_inline_embeds(
        &mut self,
        inlines: &mut [Inline],
        requests: &[PendingEmbed],
        current_source: &SourceIdentity,
        request_index: &mut usize,
        may_expand: bool,
    ) {
        for inline in inlines {
            match inline {
                Inline::EmbeddedBlock(block) => {
                    let source = match block.as_ref() {
                        Block::Embed { source, .. } => source.clone(),
                        _ => continue,
                    };
                    let request = requests.get(*request_index).cloned();
                    *request_index += 1;
                    let expanded = match request {
                        Some(request) if may_expand => {
                            self.expand_one(request, current_source)
                        }
                        Some(request) => {
                            self.nested_fallback(request, current_source)
                        }
                        None => {
                            self.warn(
                                SnapshotWarningKind::InvalidSource,
                                current_source,
                                None,
                                format!(
                                    "inline embed placeholder '{source}' has no resolved source record"
                                ),
                            );
                            Block::Paragraph(vec![Inline::Text(source)])
                        }
                    };
                    *block = Box::new(expanded);
                }
                Inline::Link { label, .. }
                | Inline::Emphasis(label)
                | Inline::Strong(label)
                | Inline::Strike(label)
                | Inline::Muted(label) => self.expand_inline_embeds(
                    label,
                    requests,
                    current_source,
                    request_index,
                    may_expand,
                ),
                Inline::Span { content, .. } => self.expand_inline_embeds(
                    content,
                    requests,
                    current_source,
                    request_index,
                    may_expand,
                ),
                Inline::Chip(chip) => self.expand_inline_embeds(
                    &mut chip.content,
                    requests,
                    current_source,
                    request_index,
                    may_expand,
                ),
                Inline::FootnoteInline { content } => self
                    .expand_inline_embeds(
                        content,
                        requests,
                        current_source,
                        request_index,
                        may_expand,
                    ),
                Inline::Text(_)
                | Inline::Anchor(_)
                | Inline::Code(_)
                | Inline::Image { .. }
                | Inline::FootnoteRef { .. }
                | Inline::Break => {}
            }
        }
    }

    fn expand_one(
        &mut self,
        request: PendingEmbed,
        requesting_source: &SourceIdentity,
    ) -> Block {
        if request.same_note
            || request.canonical_path == self.root.canonical_path
        {
            self.summary.guarded_omissions += 1;
            self.warn(
                SnapshotWarningKind::CyclicTransclusion,
                requesting_source,
                request.origin_line,
                format!("not including cyclic embed '{}'", request.label),
            );
            return self.fallback_link(&request);
        }

        let bytes = match self.store.read_canonical(
            &request.canonical_path,
            SourceRead::Content(ContentRole::Embed),
        ) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.warn(
                    SnapshotWarningKind::ReadFailure,
                    requesting_source,
                    request.origin_line,
                    format!("cannot include '{}': {error}", request.label),
                );
                return self.fallback_link(&request);
            }
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let source = match source_identity(
            &self.vault_root,
            &request.canonical_path,
        ) {
            Some(source) => source,
            None => {
                self.warn(
                    SnapshotWarningKind::InvalidSource,
                    requesting_source,
                    request.origin_line,
                    format!(
                        "cannot include '{}': resolved source is outside the vault",
                        request.label
                    ),
                );
                return self.fallback_link(&request);
            }
        };
        let index = self.fragment_index(&request.canonical_path, &text);
        let (selected, first_line) = match select_extent(
            &text,
            request.fragment.as_ref(),
            &index,
        ) {
            Ok(selection) => selection,
            Err(FragmentSelectionError::Missing) => {
                self.warn(
                    SnapshotWarningKind::MissingFragment,
                    requesting_source,
                    request.origin_line,
                    format!(
                        "cannot include '{}': fragment was not found",
                        request.label
                    ),
                );
                return self.fallback_link(&request);
            }
            Err(FragmentSelectionError::Ambiguous { count, heading }) => {
                let fragment = request
                    .fragment
                    .as_ref()
                    .map(fragment_display)
                    .unwrap_or_default();
                self.warn(
                    SnapshotWarningKind::AmbiguousFragment,
                    requesting_source,
                    request.origin_line,
                    format!(
                        "cannot include '{}': {count} {} fragments match '{fragment}'",
                        request.label,
                        if heading { "heading" } else { "block" }
                    ),
                );
                return self.fallback_link(&request);
            }
            Err(FragmentSelectionError::InvalidExtent) => {
                self.warn(
                    SnapshotWarningKind::InvalidSource,
                    requesting_source,
                    request.origin_line,
                    format!(
                        "cannot include '{}': source extent is invalid",
                        request.label
                    ),
                );
                return self.fallback_link(&request);
            }
        };
        let selected_lines = line_count(selected);
        if selected.len() > MAX_TRANSCLUSION_BYTES
            || selected_lines > MAX_TRANSCLUSION_LINES
        {
            self.summary.guarded_omissions += 1;
            self.warn(
                SnapshotWarningKind::OversizedTransclusion,
                requesting_source,
                request.origin_line,
                format!(
                    "not including '{}': selected content is {} bytes and {} lines (limits: {} bytes and {} lines)",
                    request.label,
                    selected.len(),
                    selected_lines,
                    MAX_TRANSCLUSION_BYTES,
                    MAX_TRANSCLUSION_LINES
                ),
            );
            return self.fallback_link(&request);
        }

        let syntax = match project_obsidian_syntax_selection(
            self.store,
            self.attachments,
            &source,
            &bytes,
            selected,
            first_line,
            self.settings,
        ) {
            Ok(syntax) => syntax,
            Err(error) => {
                self.warn(
                    SnapshotWarningKind::ReadFailure,
                    requesting_source,
                    request.origin_line,
                    format!("cannot project '{}': {error}", request.label),
                );
                return self.fallback_link(&request);
            }
        };
        self.summary.links.resolved += syntax.links_resolved;
        self.summary.links.unresolved += syntax.links_unresolved;
        self.warnings.extend(syntax.warnings.iter().cloned());
        self.add_assets(&syntax.assets);

        let SyntaxProjection {
            mut blocks,
            pending_embeds,
            anchors,
            ..
        } = syntax;
        let mut nested_index = 0;
        self.expand_blocks(
            &mut blocks,
            &pending_embeds,
            &source,
            &mut nested_index,
            false,
        );

        self.next_occurrence += 1;
        let prefix = self.next_occurrence;
        let (anchor_map, unique_anchor_ids, emitted_anchors) =
            self.namespace_anchors(&anchors, prefix);
        remap_block_anchors(&mut blocks, &anchor_map);
        rewrite_local_links(
            &mut blocks,
            &source,
            &unique_anchor_ids,
            &index,
            &self.vault_name,
        );
        self.summary.transclusions += 1;
        // The emitted anchor nodes are already rewritten into `blocks`; this assertion
        // keeps their source identity and presentation IDs paired at assembly time.
        debug_assert!(emitted_anchors.iter().all(|anchor| {
            anchor.identity.source == source
                && anchor.id.starts_with(&format!("embed-{prefix}-"))
        }));
        Block::Embed {
            source: request.label,
            blocks,
        }
    }

    fn nested_fallback(
        &mut self,
        request: PendingEmbed,
        requesting_source: &SourceIdentity,
    ) -> Block {
        let cyclic = request.same_note
            || request.canonical_path == requesting_source.canonical_path
            || request.canonical_path == self.root.canonical_path;
        let kind = if cyclic {
            SnapshotWarningKind::CyclicTransclusion
        } else {
            SnapshotWarningKind::NestedTransclusion
        };
        self.summary.guarded_omissions += 1;
        self.warn(
            kind,
            requesting_source,
            request.origin_line,
            if cyclic {
                format!("not following cyclic nested embed '{}'", request.label)
            } else {
                format!("not following nested embed '{}'", request.label)
            },
        );
        self.fallback_link(&request)
    }

    fn fallback_link(&self, request: &PendingEmbed) -> Block {
        let path = request.vault_relative.to_string_lossy().replace('\\', "/");
        let uri = obsidian_uri_with_fragment(
            &self.vault_name,
            &path,
            request.fragment.as_ref(),
        );
        Block::Paragraph(vec![Inline::Link {
            label: vec![Inline::Text(request.label.clone())],
            target: LinkTarget::ObsidianUri(uri),
        }])
    }

    fn fragment_index(&mut self, path: &Path, text: &str) -> FragmentIndex {
        self.fragment_indexes
            .entry(path.to_path_buf())
            .or_insert_with(|| build_fragment_index(text))
            .clone()
    }

    fn namespace_anchors(
        &mut self,
        anchors: &[SnapshotAnchor],
        occurrence: u64,
    ) -> (
        BTreeMap<(AnchorIdentity, String), SnapshotAnchor>,
        BTreeMap<AnchorIdentity, String>,
        Vec<SnapshotAnchor>,
    ) {
        let mut by_identity: BTreeMap<AnchorIdentity, Vec<String>> =
            BTreeMap::new();
        let mut by_original = BTreeMap::new();
        let mut emitted = Vec::new();
        for anchor in anchors {
            let base = format!("embed-{occurrence}-{}", anchor.id);
            let id = self.claim_anchor_id(&base);
            let namespaced = SnapshotAnchor {
                identity: anchor.identity.clone(),
                id,
            };
            by_identity
                .entry(anchor.identity.clone())
                .or_default()
                .push(namespaced.id.clone());
            by_original.insert(
                (anchor.identity.clone(), anchor.id.clone()),
                namespaced.clone(),
            );
            emitted.push(namespaced);
        }
        let unique = by_identity
            .into_iter()
            .filter_map(|(identity, ids)| {
                (ids.len() == 1).then(|| (identity, ids[0].clone()))
            })
            .collect();
        (by_original, unique, emitted)
    }

    fn claim_anchor_id(&mut self, base: &str) -> String {
        if self.used_anchor_ids.insert(base.to_string()) {
            return base.to_string();
        }
        let mut suffix = 2_u64;
        loop {
            let candidate = format!("{base}-{suffix}");
            if self.used_anchor_ids.insert(candidate.clone()) {
                return candidate;
            }
            suffix += 1;
        }
    }

    fn add_assets(&mut self, assets: &[SnapshotAsset]) {
        for asset in assets {
            if self.asset_paths.insert(asset.canonical_source_path.clone()) {
                self.assets.push(asset.clone());
            }
        }
    }

    fn warn(
        &mut self,
        kind: SnapshotWarningKind,
        source: &SourceIdentity,
        line: Option<usize>,
        message: String,
    ) {
        self.warnings.push(SnapshotWarning {
            kind,
            origin: Some(SourceLocation {
                source: source.clone(),
                line,
            }),
            message,
        });
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FragmentSelectionError {
    Missing,
    Ambiguous { count: usize, heading: bool },
    InvalidExtent,
}

fn select_extent<'a>(
    text: &'a str,
    fragment: Option<&LinkFragment>,
    index: &FragmentIndex,
) -> Result<(&'a str, usize), FragmentSelectionError> {
    let Some(fragment) = fragment else {
        let lines = text.lines().collect::<Vec<_>>();
        let Some(frontmatter_end) = strictly_closed_frontmatter_end(&lines)
        else {
            return Ok((text, 1));
        };
        let start = text
            .split_inclusive('\n')
            .take(frontmatter_end + 1)
            .map(str::len)
            .sum::<usize>();
        let first_line = frontmatter_end + 2;
        return text
            .get(start..)
            .map(|body| (body, first_line))
            .ok_or(FragmentSelectionError::InvalidExtent);
    };
    match index.lookup(fragment) {
        FragmentLookup::Missing => Err(FragmentSelectionError::Missing),
        FragmentLookup::Ambiguous { count } => {
            Err(FragmentSelectionError::Ambiguous {
                count,
                heading: matches!(fragment, LinkFragment::Heading(_)),
            })
        }
        FragmentLookup::Found(span) => text
            .get(span.byte_start..span.byte_end)
            .map(|selected| (selected, span.first_line))
            .ok_or(FragmentSelectionError::InvalidExtent),
    }
}

fn line_count(text: &str) -> usize {
    text.lines().count()
}

fn fragment_display(fragment: &LinkFragment) -> String {
    match fragment {
        LinkFragment::Heading(heading) => heading.clone(),
        LinkFragment::Block(id) => format!("^{id}"),
    }
}

fn sectionize_root(
    source: &SourceIdentity,
    blocks: Vec<Block>,
    reserved_anchor_ids: &BTreeSet<String>,
) -> (Vec<SnapshotSection>, Option<SnapshotAnchor>) {
    let mut sections = Vec::new();
    let mut current: Option<SnapshotSection> = None;
    let mut prelude = Vec::new();
    for block in blocks {
        let begins_section = matches!(
            &block,
            Block::Heading(SnapshotHeading {
                level: HeadingLevel::H1,
                ..
            })
        );
        if begins_section {
            if current
                .as_ref()
                .is_some_and(|section| !section.blocks.is_empty())
            {
                sections.push(current.take().expect("checked section"));
            }
            if !prelude.is_empty() {
                let heading = content_heading(source, reserved_anchor_ids);
                sections.push(SnapshotSection {
                    source: source.clone(),
                    heading: heading.clone(),
                    blocks: std::mem::take(&mut prelude),
                });
            }
            let Block::Heading(heading) = block else {
                unreachable!("section start is a heading")
            };
            current = Some(SnapshotSection {
                source: source.clone(),
                heading,
                blocks: Vec::new(),
            });
        } else if let Some(section) = &mut current {
            section.blocks.push(block);
        } else {
            prelude.push(block);
        }
    }
    if current
        .as_ref()
        .is_some_and(|section| !section.blocks.is_empty())
    {
        sections.push(current.expect("checked section"));
    }
    let synthetic = if prelude.is_empty() && sections.is_empty() {
        None
    } else if !prelude.is_empty() {
        let heading = content_heading(source, reserved_anchor_ids);
        sections.push(SnapshotSection {
            source: source.clone(),
            heading: heading.clone(),
            blocks: prelude,
        });
        Some(heading.anchor)
    } else {
        None
    };
    (sections, synthetic)
}

/// Assemble Bob headings after consuming only the title heading selected by
/// the caller. Intro blocks remain a preamble, and when a title H1 is
/// consumed its source H2 headings become the document's section headings.
fn sectionize_bob_root(
    source: &SourceIdentity,
    blocks: Vec<Block>,
    consumed_title_heading: Option<&str>,
) -> (Vec<Block>, Vec<SnapshotSection>) {
    let mut preamble = Vec::new();
    let mut sections = Vec::new();
    let mut current: Option<SnapshotSection> = None;
    let mut consumed_title = false;

    for block in blocks {
        if let Block::Heading(mut heading) = block {
            let is_selected_title = heading.level == HeadingLevel::H1
                && heading.anchor.identity.source == *source
                && consumed_title_heading
                    .is_some_and(|selected| heading.anchor.id == selected);
            if is_selected_title {
                if let Some(section) = current.take() {
                    sections.push(section);
                }
                consumed_title = true;
                continue;
            }

            let starts_section = heading.level == HeadingLevel::H1
                || (consumed_title && heading.level == HeadingLevel::H2);
            if starts_section {
                if let Some(section) = current.take() {
                    sections.push(section);
                }
                heading.level = HeadingLevel::H1;
                current = Some(SnapshotSection {
                    source: source.clone(),
                    heading,
                    blocks: Vec::new(),
                });
            } else if let Some(section) = &mut current {
                if consumed_title && heading.level == HeadingLevel::H3 {
                    heading.level = HeadingLevel::H2;
                }
                section.blocks.push(Block::Heading(heading));
            } else {
                if consumed_title && heading.level == HeadingLevel::H3 {
                    heading.level = HeadingLevel::H2;
                }
                preamble.push(Block::Heading(heading));
            }
        } else if let Some(section) = &mut current {
            section.blocks.push(block);
        } else {
            preamble.push(block);
        }
    }
    if let Some(section) = current {
        sections.push(section);
    }
    (preamble, sections)
}

fn outcome_history_section(
    source: &SourceIdentity,
    blocks: Vec<Block>,
    reserved: &BTreeSet<String>,
) -> SnapshotSection {
    SnapshotSection {
        source: source.clone(),
        heading: synthetic_heading(
            source,
            "Outcome history",
            "__snapshot_outcome_history",
            "snapshot-outcome-history",
            reserved,
        ),
        blocks,
    }
}

fn preamble_section(
    source: &SourceIdentity,
    blocks: Vec<Block>,
    reserved: &BTreeSet<String>,
) -> SnapshotSection {
    SnapshotSection {
        source: source.clone(),
        heading: synthetic_heading(
            source,
            "Preamble",
            "__snapshot_preamble",
            "snapshot-preamble",
            reserved,
        ),
        blocks,
    }
}

fn synthetic_heading(
    source: &SourceIdentity,
    label: &str,
    fragment: &str,
    base_id: &str,
    reserved: &BTreeSet<String>,
) -> SnapshotHeading {
    let mut id = base_id.to_string();
    let mut suffix = 2_u32;
    while reserved.contains(&id) {
        id = format!("{base_id}-{suffix}");
        suffix += 1;
    }
    SnapshotHeading {
        level: HeadingLevel::H1,
        content: vec![Inline::Text(label.to_string())],
        class: HeadingClass::Normal,
        anchor: SnapshotAnchor {
            identity: AnchorIdentity {
                source: source.clone(),
                kind: AnchorKind::Heading,
                fragment: fragment.to_string(),
            },
            id,
        },
    }
}

fn compose_bob_masthead<L: SourceLoader>(
    masthead: &mut SnapshotMasthead,
    source: &SourceIdentity,
    kind: &NoteKind,
    frontmatter: Option<&SourceFrontmatter>,
    outcome: Option<&ProjectOutcome>,
    summary: &SnapshotSummary,
    snapshot_date: chrono::NaiveDate,
    include_closed: bool,
    store: &mut SourceStore<L>,
    settings: &SnapshotSettings,
) {
    let metadata = frontmatter.map(|front| &front.metadata);
    let category = if *kind == NoteKind::Area {
        "AREA"
    } else {
        "PROJECT"
    };
    let parent = metadata
        .and_then(|metadata| parent_label(metadata, source, store, settings));
    masthead.kicker = vec![Inline::Text(match parent {
        Some(parent) => format!("{category} · {parent}"),
        None => category.to_string(),
    })];

    if let Some(outcome) = outcome {
        if !outcome.content.is_empty() {
            masthead.dek = Some(sanitize_masthead_dek(outcome.content.clone()));
        }
        for chip in &outcome.chips {
            masthead.meta.push(vec![Inline::Chip(chip.clone())]);
        }
        if outcome.status != SnapshotTaskStatus::Open {
            masthead.meta.push(vec![Inline::Chip(Chip {
                content: vec![Inline::Text(
                    outcome.status.as_str().to_string(),
                )],
                kind: ChipKind::Normal,
                target: None,
                crumbs: Vec::new(),
            })]);
        }
        masthead.meta.extend(outcome.relationships.iter().cloned());
    } else if let Some(description) = metadata
        .and_then(|metadata| metadata_value(metadata, "description"))
        .and_then(yaml_scalar_text)
        .filter(|description| !description.trim().is_empty())
    {
        masthead.dek =
            Some(sanitize_masthead_dek(vec![Inline::Text(description)]));
    }

    let created = metadata
        .and_then(|metadata| metadata_value(metadata, "created"))
        .and_then(yaml_scalar_text)
        .and_then(|value| {
            crate::native::task_fields::parse_strict_calendar_date(&value)
        })
        .or_else(|| outcome.and_then(|outcome| outcome.created));
    if let Some(created) = created {
        masthead.meta.push(vec![Inline::Text(format!(
            "Started {}",
            date_label(created)
        ))]);
    }

    if outcome.is_none()
        && *kind == NoteKind::TerminalProject
        && let Some(status) = metadata
            .and_then(|metadata| metadata_value(metadata, "status"))
            .and_then(yaml_scalar_text)
    {
        let status = ProjectStatus::parse(Some(&status));
        if matches!(status, ProjectStatus::Done | ProjectStatus::Canceled) {
            masthead.meta.push(vec![Inline::Chip(Chip {
                content: vec![Inline::Text(status.label().to_string())],
                kind: ChipKind::Normal,
                target: None,
                crumbs: Vec::new(),
            })]);
        }
    }

    const STATUSES: [SnapshotTaskStatus; 6] = [
        SnapshotTaskStatus::Open,
        SnapshotTaskStatus::Next,
        SnapshotTaskStatus::Wip,
        SnapshotTaskStatus::Blocked,
        SnapshotTaskStatus::Done,
        SnapshotTaskStatus::Canceled,
    ];
    let mut stats = Vec::with_capacity(7);
    for status in STATUSES {
        let count = summary.task_counts.get(&status).copied().unwrap_or(0);
        if status == SnapshotTaskStatus::Blocked {
            stats.push(StatusCount { status, count });
            let scheduled = summary
                .task_counts
                .get(&SnapshotTaskStatus::Scheduled)
                .copied()
                .unwrap_or(0);
            if scheduled > 0 {
                stats.push(StatusCount {
                    status: SnapshotTaskStatus::Scheduled,
                    count: scheduled,
                });
            }
        } else {
            stats.push(StatusCount { status, count });
        }
    }
    masthead.stats = stats;
    masthead.omitted = Some(vec![Inline::Text(format!(
        "Omitted: {} closed · {} self-snapshot",
        summary.omitted_closed_tasks, summary.omitted_self_snapshot_tasks
    ))]);

    let date = date_label(snapshot_date);
    let mut snapshot_line = vec![Inline::Text("Snapshot of ".to_string())];
    snapshot_line.extend(masthead.display_title.iter().cloned());
    snapshot_line.push(Inline::Text(format!(" · {} · {date}", source.route)));
    masthead.snapshot_line = snapshot_line;
    masthead.footer = masthead.display_title.clone();
    masthead.footer.push(Inline::Text(format!(
        " · {date}{}",
        if include_closed {
            " · closed tasks included"
        } else {
            ""
        }
    )));
}

fn date_label(date: chrono::NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

fn metadata_value<'a>(
    metadata: &'a YamlValue,
    key: &str,
) -> Option<&'a YamlValue> {
    metadata
        .as_mapping()?
        .get(YamlValue::String(key.to_string()))
}

/// Strip leftover Obsidian wikilink syntax from masthead dek inlines so
/// generic `[[area]]` / `[[project]]` type notes never print as raw
/// source. Already-resolved links stay links. Fragment whitespace is
/// kept so parsed Text + Strong + Link nodes still read as one sentence.
fn sanitize_masthead_dek(inlines: Vec<Inline>) -> Vec<Inline> {
    inlines
        .into_iter()
        .flat_map(sanitize_masthead_dek_inline)
        .collect()
}

fn sanitize_masthead_dek_inline(inline: Inline) -> Vec<Inline> {
    match inline {
        Inline::Text(text) => {
            let cleaned = replace_wikilinks_for_excerpt(&text);
            if cleaned.is_empty() {
                Vec::new()
            } else {
                vec![Inline::Text(cleaned)]
            }
        }
        Inline::Link { label, target } => vec![Inline::Link {
            label: sanitize_masthead_dek(label),
            target,
        }],
        Inline::Emphasis(items) => {
            vec![Inline::Emphasis(sanitize_masthead_dek(items))]
        }
        Inline::Strong(items) => {
            vec![Inline::Strong(sanitize_masthead_dek(items))]
        }
        Inline::Strike(items) => {
            vec![Inline::Strike(sanitize_masthead_dek(items))]
        }
        Inline::Muted(items) => {
            vec![Inline::Muted(sanitize_masthead_dek(items))]
        }
        other => vec![other],
    }
}

fn yaml_scalar_text(value: &YamlValue) -> Option<String> {
    match value {
        YamlValue::String(value) => Some(value.clone()),
        YamlValue::Sequence(items) => {
            let item = items.first()?;
            let inner = yaml_scalar_text(item)?;
            if matches!(item, YamlValue::Sequence(_)) {
                Some(format!("[[{inner}]]"))
            } else {
                Some(inner)
            }
        }
        YamlValue::Tagged(tagged) => yaml_scalar_text(&tagged.value),
        _ => None,
    }
}

fn parent_label<L: SourceLoader>(
    metadata: &YamlValue,
    source: &SourceIdentity,
    store: &mut SourceStore<L>,
    settings: &SnapshotSettings,
) -> Option<String> {
    let raw = yaml_scalar_text(metadata_value(metadata, "parent")?)?;
    let parsed = super::resolve::parse_link_target(&raw);
    // The generic root `[[area]]` parent is never printed; match the
    // parsed note part case-insensitively, the same way `projects`
    // treats the root type notes. A configured vault-root target with no
    // folder is never printed either.
    if parsed.note.eq_ignore_ascii_case("area")
        || crate::native::vault_root::is_vault_root_link_target(&parsed.note)
    {
        return None;
    }
    if let Some(alias) = parsed
        .alias
        .as_ref()
        .filter(|alias| !alias.trim().is_empty())
    {
        return Some(alias.clone());
    }
    if parsed.note.is_empty() {
        return None;
    }

    // Reuse the syntax projector's title-candidate rules with the same
    // SourceStore so linked, emphasized, commented, and fenced titles all
    // project to readable text. The projection shares the cached source
    // bytes (one-read invariant), never expands embeds, and never recurses
    // into parent rendering.
    let readable = store
        .vault_notes()
        .resolve_note(Path::new(&source.vault_relative_path), &parsed)
        .ok()
        .and_then(|resolved| {
            let vault_root = store.vault_root().to_path_buf();
            let identity =
                source_identity(&vault_root, &resolved.canonical_path)?;
            let mut attachments =
                AttachmentIndex::new(store.vault_root().to_path_buf());
            project_obsidian_syntax_as(
                store,
                &mut attachments,
                &identity,
                settings,
                SourceRead::Lookup,
            )
            .ok()
            .and_then(|projection| projection.title_candidate)
            .map(|candidate| candidate.display_text)
            .filter(|text| !text.trim().is_empty())
        });
    readable.or_else(|| {
        parsed
            .note
            .rsplit('/')
            .next()
            .map(|name| name.trim_end_matches(".md").replace(['_', '-'], " "))
            .filter(|name| !name.trim().is_empty())
    })
}

fn finalize_bob_sections(
    preamble: &mut Vec<Block>,
    sections: &mut Vec<SnapshotSection>,
    omitted_closed: u64,
    include_closed: bool,
) -> u64 {
    let mut omitted_sections = prune_bob_blocks(preamble, LaneScope::default());
    let mut retained: Vec<SnapshotSection> = Vec::with_capacity(sections.len());
    for mut section in std::mem::take(sections) {
        omitted_sections += prune_bob_blocks(
            &mut section.blocks,
            LaneScope::below(&section.heading),
        );
        let title = plain_inline_text(&section.heading.content);
        if title == TITLE_CLOSED {
            omitted_sections += 1;
            if let Some(previous) = retained.last_mut() {
                previous.blocks.append(&mut section.blocks);
            } else {
                preamble.append(&mut section.blocks);
            }
            continue;
        }
        if LaneScope::default().is_lane(&section.heading) {
            section.heading.class = HeadingClass::Lane;
        }
        if title == "Tasks" && !has_task(&section.blocks) {
            let mut empty = "No open tasks".to_string();
            if !include_closed && omitted_closed > 0 {
                empty
                    .push_str(&format!(" · {omitted_closed} closed not shown"));
            }
            section
                .blocks
                .push(Block::EmptyState(vec![Inline::Text(empty)]));
        }
        if section.blocks.is_empty() && title != "Tasks" {
            omitted_sections += 1;
        } else {
            retained.push(section);
        }
    }
    *sections = retained;
    omitted_sections
}

/// `lanes` is the scope the blocks are in. Blocks nested in one of them, such
/// as an embedded note, start their own.
fn prune_bob_blocks(blocks: &mut Vec<Block>, mut lanes: LaneScope) -> u64 {
    for block in blocks.iter_mut() {
        match block {
            Block::Task(task) => {
                prune_bob_inlines(&mut task.content);
                for chip in task.chips.iter_mut() {
                    prune_bob_inlines(&mut chip.content);
                }
                let mut children = std::mem::take(&mut task.children);
                prune_bob_blocks(&mut children, LaneScope::default());
                task.children = children;
            }
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                prune_bob_inlines(inlines);
            }
            Block::Heading(heading) => {
                prune_bob_inlines(&mut heading.content);
            }
            Block::List { items, .. } => {
                for item in items {
                    prune_bob_inlines(&mut item.content);
                    prune_bob_blocks(&mut item.children, LaneScope::default());
                }
            }
            Block::LabeledRow { label, items } => {
                prune_bob_inlines(label);
                for item in items {
                    prune_bob_inlines(item);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                prune_bob_inlines(label);
                if let Some(date) = date {
                    prune_bob_inlines(date);
                }
                prune_bob_inlines(content);
            }
            Block::MissingImage { label } => {
                prune_bob_inlines(label);
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => {
                prune_bob_blocks(blocks, LaneScope::default());
            }
            Block::Callout { title, blocks, .. } => {
                prune_bob_inlines(title);
                prune_bob_blocks(blocks, LaneScope::default());
            }
            _ => {}
        }
    }

    for block in blocks.iter_mut() {
        if let Block::Heading(heading) = block
            && lanes.is_lane(heading)
        {
            heading.class = HeadingClass::Lane;
        }
    }

    let mut remove = vec![false; blocks.len()];
    let mut omitted_heading = vec![false; blocks.len()];
    for index in 0..blocks.len() {
        match &blocks[index] {
            Block::Paragraph(inlines) if badge_row(inlines) => {
                remove[index] = true;
            }
            Block::Heading(heading) => {
                let title = plain_inline_text(&heading.content);
                if title == TITLE_CLOSED {
                    remove[index] = true;
                    omitted_heading[index] = true;
                    continue;
                }
                let next_heading = (index + 1..blocks.len()).find(|next| {
                    matches!(
                        &blocks[*next],
                        Block::Heading(next_heading)
                            if heading_rank(next_heading.level) <= heading_rank(heading.level)
                    )
                });
                let end = next_heading.unwrap_or(blocks.len());
                if !blocks[index + 1..end].iter().any(block_has_visible_content)
                {
                    remove[index] = true;
                    omitted_heading[index] = true;
                }
            }
            _ => {}
        }
    }
    let removed =
        omitted_heading.iter().filter(|removed| **removed).count() as u64;
    *blocks = std::mem::take(blocks)
        .into_iter()
        .enumerate()
        .filter_map(|(index, block)| (!remove[index]).then_some(block))
        .collect();
    removed
}

fn prune_bob_inlines(inlines: &mut [Inline]) {
    for inline in inlines.iter_mut() {
        match inline {
            Inline::EmbeddedBlock(inner) => {
                let mut nested = vec![std::mem::replace(
                    inner.as_mut(),
                    Block::Paragraph(Vec::new()),
                )];
                prune_bob_blocks(&mut nested, LaneScope::default());
                **inner = nested.into_iter().next().expect("embedded block");
            }
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => prune_bob_inlines(label),
            Inline::Chip(chip) => prune_bob_inlines(&mut chip.content),
            _ => {}
        }
    }
}

fn badge_row(inlines: &[Inline]) -> bool {
    let mut source = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => source.push_str(text),
            Inline::Code(text) => {
                source.push('`');
                source.push_str(text);
                source.push('`');
            }
            Inline::Link { label, target }
                if matches!(label.as_slice(), [Inline::Code(_)])
                    && badge_chip_target(target) =>
            {
                let Inline::Code(text) = &label[0] else {
                    unreachable!()
                };
                let anchor = match target {
                    LinkTarget::Url(url) if url.starts_with('#') => {
                        url.as_str()
                    }
                    _ => "#Tasks",
                };
                source.push_str(&format!("[`{text}`]({anchor})"));
            }
            _ => return false,
        }
    }
    is_badge_row(&source)
}

/// Generated status chips are either resolved heading links or Markdown
/// `#…` URLs (including percent-encoded nested anchors). Reconstructing
/// them as the generated chip grammar lets [`is_badge_row`] stay the
/// single format authority.
fn badge_chip_target(target: &LinkTarget) -> bool {
    match target {
        LinkTarget::Internal(_) | LinkTarget::ScopedInternal { .. } => true,
        LinkTarget::Url(url) => url.starts_with('#'),
        LinkTarget::ObsidianUri(_) => false,
    }
}

fn plain_inline_text(inlines: &[Inline]) -> String {
    let mut output = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => output.push_str(text),
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => {
                output.push_str(&plain_inline_text(label))
            }
            Inline::Span { content, .. } => {
                output.push_str(&plain_inline_text(content))
            }
            Inline::Chip(chip) => {
                output.push_str(&plain_inline_text(&chip.content))
            }
            Inline::Break => output.push(' '),
            Inline::FootnoteInline { content } => {
                output.push_str(&plain_inline_text(content))
            }
            Inline::FootnoteRef { label } => {
                output.push_str("[^");
                output.push_str(label);
                output.push(']');
            }
            Inline::Anchor(_)
            | Inline::Image { .. }
            | Inline::EmbeddedBlock(_) => {}
        }
    }
    output.trim().to_string()
}

fn heading_rank(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
    }
}

fn block_has_visible_content(block: &Block) -> bool {
    match block {
        Block::Heading(_) => false,
        Block::MicroHeading { .. } => true,
        Block::Paragraph(content) | Block::EmptyState(content) => {
            !plain_inline_text(content).is_empty()
                || inline_has_visible_content(content)
        }
        Block::List { items, .. } => items.iter().any(|item| {
            !plain_inline_text(&item.content).is_empty()
                || inline_has_visible_content(&item.content)
                || item.children.iter().any(block_has_visible_content)
        }),
        Block::Task(_) | Block::Code { .. } | Block::Image { .. } => true,
        Block::LabeledRow { label, items } => {
            !items.is_empty()
                || inline_has_visible_content(label)
                || items.iter().any(|item| inline_has_visible_content(item))
        }
        Block::LogRow { .. } | Block::MissingImage { .. } => true,
        Block::Embed { blocks, .. }
        | Block::LiveQuery { blocks }
        | Block::Compact { blocks }
        | Block::Callout { blocks, .. }
        | Block::Quote { blocks } => {
            blocks.iter().any(block_has_visible_content)
        }
        Block::FootnoteDef { content, .. } => {
            !plain_inline_text(content).is_empty()
                || inline_has_visible_content(content)
        }
    }
}

fn inline_has_visible_content(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::EmbeddedBlock(inner) => {
            block_has_visible_content(inner.as_ref())
        }
        Inline::Link { label, .. }
        | Inline::Emphasis(label)
        | Inline::Strong(label)
        | Inline::Strike(label)
        | Inline::Muted(label) => inline_has_visible_content(label),
        Inline::Chip(chip) => inline_has_visible_content(&chip.content),
        _ => false,
    })
}

fn has_task(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Task(_) => true,
        Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
            has_task_in_inlines(inlines)
        }
        Block::Heading(heading) => has_task_in_inlines(&heading.content),
        Block::List { items, .. } => items.iter().any(|item| {
            has_task_in_inlines(&item.content) || has_task(&item.children)
        }),
        Block::LabeledRow { label, items } => {
            has_task_in_inlines(label)
                || items.iter().any(|item| has_task_in_inlines(item))
        }
        Block::LogRow {
            label,
            date,
            content,
            ..
        } => {
            has_task_in_inlines(label)
                || date.as_ref().is_some_and(|date| has_task_in_inlines(date))
                || has_task_in_inlines(content)
        }
        Block::MissingImage { label } => has_task_in_inlines(label),
        Block::Embed { blocks, .. }
        | Block::LiveQuery { blocks }
        | Block::Compact { blocks }
        | Block::Quote { blocks } => has_task(blocks),
        Block::Callout { title, blocks, .. } => {
            has_task_in_inlines(title) || has_task(blocks)
        }
        _ => false,
    })
}

fn has_task_in_inlines(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::EmbeddedBlock(inner) => {
            has_task(std::slice::from_ref(inner.as_ref()))
        }
        Inline::Link { label, .. }
        | Inline::Emphasis(label)
        | Inline::Strong(label)
        | Inline::Strike(label)
        | Inline::Muted(label) => has_task_in_inlines(label),
        Inline::Chip(chip) => has_task_in_inlines(&chip.content),
        _ => false,
    })
}

fn count_block_statuses(
    blocks: &[Block],
    counts: &mut BTreeMap<SnapshotTaskStatus, u64>,
) {
    count_blocks(blocks, counts);
}

fn count_visible_log_entries(
    preamble: &[Block],
    sections: &[SnapshotSection],
    closed: Option<&SnapshotSection>,
) -> (u64, u64, u64) {
    let mut counts = (0, 0, 0);
    count_log_blocks(preamble, &mut counts);
    for section in sections {
        count_log_blocks(&section.blocks, &mut counts);
    }
    if let Some(section) = closed {
        count_log_blocks(&section.blocks, &mut counts);
    }
    counts
}

fn count_log_blocks(blocks: &[Block], counts: &mut (u64, u64, u64)) {
    for block in blocks {
        match block {
            Block::Task(task) => {
                for chip in &task.chips {
                    if let Some(text) = chip.content.iter().find_map(|inline| {
                        if let Inline::Text(text) = inline {
                            Some(text.as_str())
                        } else {
                            None
                        }
                    }) && let Some(value) = text
                        .strip_prefix("moved ")
                        .and_then(|value| value.strip_suffix('×'))
                        .and_then(|value| value.parse::<u64>().ok())
                    {
                        counts.0 += value;
                    }
                }
                count_log_inlines(&task.content, counts);
                for chip in &task.chips {
                    count_log_inlines(&chip.content, counts);
                }
                count_log_blocks(&task.children, counts);
            }
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                count_log_inlines(inlines, counts);
            }
            Block::Heading(heading) => {
                count_log_inlines(&heading.content, counts);
            }
            Block::List { items, .. } => {
                for item in items {
                    count_log_inlines(&item.content, counts);
                    if let Some(source) = item.source.as_ref()
                        && let Some(kind) = parse_managed_task_log_marker(
                            source.semantic_line(),
                        )
                    {
                        let entries = item
                            .children
                            .iter()
                            .map(|child| match child {
                                Block::List { items, .. } => items.len() as u64,
                                _ => 0,
                            })
                            .sum::<u64>();
                        match kind {
                            ManagedTaskLogKind::Schedule => counts.0 += entries,
                            ManagedTaskLogKind::Work => counts.1 += entries,
                            ManagedTaskLogKind::Rotten => counts.2 += entries,
                            ManagedTaskLogKind::Reopen
                            | ManagedTaskLogKind::Agent => {}
                        }
                    }
                    count_log_blocks(&item.children, counts);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                older_count,
            } => {
                match plain_inline_text(label).as_str() {
                    "MOVED" => counts.0 += 1,
                    "WORKED" => counts.1 += 1 + older_count.unwrap_or(0),
                    "KEPT" => counts.2 += 1 + older_count.unwrap_or(0),
                    _ => {}
                }
                count_log_inlines(label, counts);
                if let Some(date) = date {
                    count_log_inlines(date, counts);
                }
                count_log_inlines(content, counts);
            }
            Block::LabeledRow { label, items } => {
                count_log_inlines(label, counts);
                for item in items {
                    count_log_inlines(item, counts);
                }
            }
            Block::MissingImage { label } => {
                count_log_inlines(label, counts);
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => count_log_blocks(blocks, counts),
            Block::Callout { title, blocks, .. } => {
                count_log_inlines(title, counts);
                count_log_blocks(blocks, counts);
            }
            _ => {}
        }
    }
}

fn count_log_inlines(inlines: &[Inline], counts: &mut (u64, u64, u64)) {
    for inline in inlines {
        match inline {
            Inline::EmbeddedBlock(inner) => {
                count_log_blocks(std::slice::from_ref(inner.as_ref()), counts);
            }
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => count_log_inlines(label, counts),
            Inline::Chip(chip) => count_log_inlines(&chip.content, counts),
            _ => {}
        }
    }
}

/// Prose notes keep prelude blocks as a preamble so the body follows the
/// masthead with no synthetic Content heading.
fn peel_prose_content_heading(
    mut sections: Vec<SnapshotSection>,
    synthetic_anchor: Option<SnapshotAnchor>,
) -> (Vec<Block>, Vec<SnapshotSection>, Option<SnapshotAnchor>) {
    match sections.first() {
        Some(section)
            if section.heading.anchor.identity.fragment
                == "__snapshot_content" =>
        {
            let heading = sections.remove(0);
            (heading.blocks, sections, None)
        }
        _ => (Vec::new(), sections, synthetic_anchor),
    }
}

fn content_heading(
    source: &SourceIdentity,
    reserved_anchor_ids: &BTreeSet<String>,
) -> SnapshotHeading {
    let base = "snapshot-content";
    let mut id = base.to_string();
    let mut suffix = 2_u32;
    while reserved_anchor_ids.contains(&id) {
        id = format!("{base}-{suffix}");
        suffix += 1;
    }
    SnapshotHeading {
        level: HeadingLevel::H1,
        content: vec![Inline::Text("Content".to_string())],
        class: HeadingClass::Normal,
        anchor: SnapshotAnchor {
            identity: AnchorIdentity {
                source: source.clone(),
                kind: AnchorKind::Heading,
                fragment: "__snapshot_content".to_string(),
            },
            id,
        },
    }
}

fn collect_section_anchors(
    section: &SnapshotSection,
    anchors: &mut Vec<SnapshotAnchor>,
) {
    anchors.push(section.heading.anchor.clone());
    collect_inline_anchors(&section.heading.content, anchors);
    collect_block_anchors(&section.blocks, anchors);
}

fn collect_block_anchors(blocks: &[Block], anchors: &mut Vec<SnapshotAnchor>) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                collect_inline_anchors(inlines, anchors)
            }
            Block::Heading(heading) => {
                anchors.push(heading.anchor.clone());
                collect_inline_anchors(&heading.content, anchors);
            }
            Block::MicroHeading { anchor, content } => {
                anchors.push(anchor.clone());
                collect_inline_anchors(content, anchors);
            }
            Block::Task(task) => {
                if let Some(anchor) = &task.anchor {
                    anchors.push(anchor.clone());
                }
                collect_inline_anchors(&task.content, anchors);
                for chip in &task.chips {
                    collect_inline_anchors(&chip.content, anchors);
                }
                collect_block_anchors(&task.children, anchors);
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_inline_anchors(&item.content, anchors);
                    collect_block_anchors(&item.children, anchors);
                }
            }
            Block::LabeledRow { label, items } => {
                collect_inline_anchors(label, anchors);
                for item in items {
                    collect_inline_anchors(item, anchors);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                collect_inline_anchors(label, anchors);
                if let Some(date) = date {
                    collect_inline_anchors(date, anchors);
                }
                collect_inline_anchors(content, anchors);
            }
            Block::MissingImage { label } => {
                collect_inline_anchors(label, anchors)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => collect_block_anchors(blocks, anchors),
            Block::Callout { title, blocks, .. } => {
                collect_inline_anchors(title, anchors);
                collect_block_anchors(blocks, anchors);
            }
            Block::FootnoteDef { content, .. } => {
                collect_inline_anchors(content, anchors)
            }
            Block::Code { .. } | Block::Image { .. } => {}
        }
    }
}

fn collect_inline_anchors(
    inlines: &[Inline],
    anchors: &mut Vec<SnapshotAnchor>,
) {
    for inline in inlines {
        match inline {
            Inline::Anchor(anchor) => anchors.push(anchor.clone()),
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => collect_inline_anchors(label, anchors),
            Inline::Span { content, .. } => {
                collect_inline_anchors(content, anchors)
            }
            Inline::Chip(chip) => {
                collect_inline_anchors(&chip.content, anchors)
            }
            Inline::EmbeddedBlock(block) => collect_block_anchors(
                std::slice::from_ref(block.as_ref()),
                anchors,
            ),
            Inline::FootnoteInline { content } => {
                collect_inline_anchors(content, anchors)
            }
            Inline::Text(_)
            | Inline::Code(_)
            | Inline::Image { .. }
            | Inline::FootnoteRef { .. }
            | Inline::Break => {}
        }
    }
}

fn count_task_statuses(
    sections: &[SnapshotSection],
    counts: &mut BTreeMap<SnapshotTaskStatus, u64>,
) {
    for section in sections {
        count_blocks(&section.blocks, counts);
    }
}

fn count_blocks(
    blocks: &[Block],
    counts: &mut BTreeMap<SnapshotTaskStatus, u64>,
) {
    for block in blocks {
        match block {
            Block::Task(task) => {
                *counts.entry(task.status).or_default() += 1;
                count_inlines(&task.content, counts);
                for chip in &task.chips {
                    count_inlines(&chip.content, counts);
                }
                count_blocks(&task.children, counts);
            }
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                count_inlines(inlines, counts);
            }
            Block::Heading(heading) => {
                count_inlines(&heading.content, counts);
            }
            Block::List { items, .. } => {
                for item in items {
                    count_inlines(&item.content, counts);
                    count_blocks(&item.children, counts);
                }
            }
            Block::LabeledRow { label, items } => {
                count_inlines(label, counts);
                for item in items {
                    count_inlines(item, counts);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                count_inlines(label, counts);
                if let Some(date) = date {
                    count_inlines(date, counts);
                }
                count_inlines(content, counts);
            }
            Block::MissingImage { label } => {
                count_inlines(label, counts);
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Callout { blocks, .. }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => count_blocks(blocks, counts),
            _ => {}
        }
    }
}

fn count_inlines(
    inlines: &[Inline],
    counts: &mut BTreeMap<SnapshotTaskStatus, u64>,
) {
    for inline in inlines {
        match inline {
            Inline::EmbeddedBlock(inner) => {
                count_blocks(std::slice::from_ref(inner.as_ref()), counts);
            }
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => count_inlines(label, counts),
            Inline::Chip(chip) => count_inlines(&chip.content, counts),
            _ => {}
        }
    }
}

fn unique_asset_count(assets: &[SnapshotAsset]) -> usize {
    assets
        .iter()
        .map(|asset| &asset.canonical_source_path)
        .collect::<HashSet<_>>()
        .len()
}

fn remap_block_anchors(
    blocks: &mut [Block],
    mapping: &BTreeMap<(AnchorIdentity, String), SnapshotAnchor>,
) {
    for block in blocks {
        match block {
            Block::Heading(heading) => {
                if let Some(anchor) = mapping.get(&(
                    heading.anchor.identity.clone(),
                    heading.anchor.id.clone(),
                )) {
                    heading.anchor = anchor.clone();
                }
                remap_inline_anchors(&mut heading.content, mapping);
            }
            Block::MicroHeading { anchor, content } => {
                if let Some(mapped) =
                    mapping.get(&(anchor.identity.clone(), anchor.id.clone()))
                {
                    *anchor = mapped.clone();
                }
                remap_inline_anchors(content, mapping);
            }
            Block::Task(task) => {
                if let Some(original) = &task.anchor
                    && let Some(anchor) = mapping
                        .get(&(original.identity.clone(), original.id.clone()))
                {
                    task.anchor = Some(anchor.clone());
                }
                remap_inline_anchors(&mut task.content, mapping);
                for chip in &mut task.chips {
                    remap_inline_anchors(&mut chip.content, mapping);
                }
                remap_block_anchors(&mut task.children, mapping);
            }
            Block::List { items, .. } => {
                for ListItem {
                    content, children, ..
                } in items
                {
                    remap_inline_anchors(content, mapping);
                    remap_block_anchors(children, mapping);
                }
            }
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                remap_inline_anchors(inlines, mapping)
            }
            Block::LabeledRow { label, items } => {
                remap_inline_anchors(label, mapping);
                for item in items {
                    remap_inline_anchors(item, mapping);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                remap_inline_anchors(label, mapping);
                if let Some(date) = date {
                    remap_inline_anchors(date, mapping);
                }
                remap_inline_anchors(content, mapping);
            }
            Block::MissingImage { label } => {
                remap_inline_anchors(label, mapping)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => remap_block_anchors(blocks, mapping),
            Block::Callout { title, blocks, .. } => {
                remap_inline_anchors(title, mapping);
                remap_block_anchors(blocks, mapping);
            }
            Block::FootnoteDef { content, .. } => {
                remap_inline_anchors(content, mapping)
            }
            Block::Code { .. } | Block::Image { .. } => {}
        }
    }
}

fn remap_inline_anchors(
    inlines: &mut [Inline],
    mapping: &BTreeMap<(AnchorIdentity, String), SnapshotAnchor>,
) {
    for inline in inlines {
        match inline {
            Inline::Anchor(anchor) => {
                if let Some(replacement) =
                    mapping.get(&(anchor.identity.clone(), anchor.id.clone()))
                {
                    *anchor = replacement.clone();
                }
            }
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => remap_inline_anchors(label, mapping),
            Inline::Span { content, .. } => {
                remap_inline_anchors(content, mapping)
            }
            Inline::Chip(chip) => {
                remap_inline_anchors(&mut chip.content, mapping)
            }
            Inline::EmbeddedBlock(block) => remap_block_anchors(
                std::slice::from_mut(block.as_mut()),
                mapping,
            ),
            Inline::FootnoteInline { content } => {
                remap_inline_anchors(content, mapping)
            }
            Inline::Text(_)
            | Inline::Code(_)
            | Inline::Image { .. }
            | Inline::FootnoteRef { .. }
            | Inline::Break => {}
        }
    }
}

fn rewrite_local_links(
    blocks: &mut [Block],
    source: &SourceIdentity,
    local_anchors: &BTreeMap<AnchorIdentity, String>,
    full_index: &FragmentIndex,
    vault_name: &str,
) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                rewrite_inlines(
                    inlines,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                )
            }
            Block::Heading(heading) => rewrite_inlines(
                &mut heading.content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Block::MicroHeading { content, .. } => rewrite_inlines(
                content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Block::List { items, .. } => {
                for item in items {
                    rewrite_inlines(
                        &mut item.content,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                    rewrite_local_links(
                        &mut item.children,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                }
            }
            Block::Task(task) => {
                rewrite_inlines(
                    &mut task.content,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
                for chip in &mut task.chips {
                    rewrite_inlines(
                        &mut chip.content,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                    if let Some(target) = &mut chip.target {
                        rewrite_target(
                            target,
                            source,
                            local_anchors,
                            full_index,
                            vault_name,
                        );
                    }
                }
                rewrite_local_links(
                    &mut task.children,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
            }
            Block::LabeledRow { label, items } => {
                rewrite_inlines(
                    label,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
                for item in items {
                    rewrite_inlines(
                        item,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                rewrite_inlines(
                    label,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
                if let Some(date) = date {
                    rewrite_inlines(
                        date,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                }
                rewrite_inlines(
                    content,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
            }
            Block::MissingImage { label } => rewrite_inlines(
                label,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Block::Embed { source: _, blocks }
            | Block::LiveQuery { blocks }
            | Block::Callout {
                title: _, blocks, ..
            }
            | Block::Compact { blocks }
            | Block::Quote { blocks } => rewrite_local_links(
                blocks,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Block::FootnoteDef { content, .. } => rewrite_inlines(
                content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Block::Code { .. } | Block::Image { .. } => {}
        }
    }
}

fn rewrite_inlines(
    inlines: &mut [Inline],
    source: &SourceIdentity,
    local_anchors: &BTreeMap<AnchorIdentity, String>,
    full_index: &FragmentIndex,
    vault_name: &str,
) {
    for inline in inlines {
        match inline {
            Inline::Link { label, target } => {
                rewrite_target(
                    target,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
                rewrite_inlines(
                    label,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
            }
            Inline::Emphasis(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Muted(content) => rewrite_inlines(
                content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Inline::Span { content, .. } => rewrite_inlines(
                content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Inline::Chip(chip) => {
                rewrite_inlines(
                    &mut chip.content,
                    source,
                    local_anchors,
                    full_index,
                    vault_name,
                );
                if let Some(target) = &mut chip.target {
                    rewrite_target(
                        target,
                        source,
                        local_anchors,
                        full_index,
                        vault_name,
                    );
                }
            }
            Inline::EmbeddedBlock(block) => rewrite_local_links(
                std::slice::from_mut(block.as_mut()),
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Inline::FootnoteInline { content } => rewrite_inlines(
                content,
                source,
                local_anchors,
                full_index,
                vault_name,
            ),
            Inline::Text(_)
            | Inline::Anchor(_)
            | Inline::Code(_)
            | Inline::Image { .. }
            | Inline::FootnoteRef { .. }
            | Inline::Break => {}
        }
    }
}

fn rewrite_target(
    target: &mut LinkTarget,
    source: &SourceIdentity,
    local_anchors: &BTreeMap<AnchorIdentity, String>,
    full_index: &FragmentIndex,
    vault_name: &str,
) {
    let LinkTarget::Internal(identity) = target else {
        return;
    };
    if identity.source.canonical_path != source.canonical_path {
        return;
    }
    if let Some(presentation_id) = local_anchors.get(identity) {
        *target = LinkTarget::ScopedInternal {
            identity: identity.clone(),
            presentation_id: presentation_id.clone(),
        };
        return;
    }
    let fragment = match identity.kind {
        AnchorKind::Heading => LinkFragment::Heading(identity.fragment.clone()),
        AnchorKind::Block => LinkFragment::Block(identity.fragment.clone()),
    };
    // A link to content outside this selected slice opens the source note in
    // Obsidian. The syntax projector only creates Internal targets for known
    // fragments, so this cannot fabricate an anchor for a missing target.
    if !matches!(full_index.lookup(&fragment), FragmentLookup::Missing) {
        let path = identity.source.vault_relative_path.replace('\\', "/");
        *target = LinkTarget::ObsidianUri(obsidian_uri_with_fragment(
            vault_name,
            &path,
            Some(&fragment),
        ));
    }
}

#[cfg(test)]
mod tests;
