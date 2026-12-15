//! Engine-neutral album edition model: membership, grouping, typed fields.
//!
//! One [`AlbumEdition`] is built from a single read of the album note and
//! each member through the caller's [`SourceStore`]. Every ordering and
//! grouping rule reuses the same `albums` and `records` code as `bob albums`
//! and the `[!records]` index, so the edition can never disagree with them.
//! This module performs no rendering and is not yet wired into
//! `plan_snapshot`; `bob ref create` behaviour is unchanged.

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use crate::native::{
    albums::{
        confined_album_route,
        create::render_intro,
        grouping::{
            group_album_records, GroupingRecord, RecordGroup, RecordGrouping,
            MISSING_SUBGROUP,
        },
        index::{tally_text, RecordNouns},
        parse_album_declaration,
        projection::{
            classify_member_fields, featured_field_keys,
            frontmatter_line_count, record_chrome,
        },
        prose_story::Story,
        registry::{AlbumRegistry, DiscoveryHealth, RouteResolution},
        report::{resolved_plural, resolved_singular},
        tracks::{
            effective_track_fields, project_track_membership, TrackMembership,
        },
        walk::is_walk_or_nav_line,
    },
    highlights_ref::note_snapshot::classify::SourceLoader,
    host_catalog::owned_regions,
    markdown::{closes_fence, fence_marker},
    records::{
        catalog::{list_folder_candidates, staged_record, IndexedRecord},
        choice_outline::ChoiceOutline,
        schema::{
            effective_description, FieldKind, RecordChoice, RecordField,
            RecordType, IDENTITY_FIELD_NAMES,
        },
    },
};

use super::classify::{sha256_hex, ContentRole, SourceRead, SourceStore};

pub(crate) use crate::native::albums::projection::{
    AlbumDensity, AlbumField, FieldDisplay,
};

/// Fail-closed refusal from album-edition loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumEditionError {
    pub(crate) message: String,
    pub(crate) hint: Option<String>,
}

impl AlbumEditionError {
    fn new(message: impl Into<String>, hint: Option<String>) -> Self {
        Self {
            message: message.into(),
            hint,
        }
    }

    fn refuse(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
        }
    }
}

impl fmt::Display for AlbumEditionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.message)?;
        if let Some(hint) = &self.hint {
            write!(formatter, "\nhint: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for AlbumEditionError {}

/// One provenance input: vault route plus SHA-256 of the exact store bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumSource {
    pub(crate) route: String,
    pub(crate) sha256: String,
}

/// Counters for the dry-run summary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AlbumCounters {
    pub(crate) records: usize,
    pub(crate) occupied_groups: usize,
    pub(crate) declared_groups: usize,
    pub(crate) empty_groups: usize,
    pub(crate) full: usize,
    pub(crate) row: usize,
    pub(crate) bare: usize,
    pub(crate) needs: usize,
    pub(crate) legacy_sources_omitted: usize,
    pub(crate) hidden_keys: usize,
    pub(crate) walk_lines_removed: usize,
    pub(crate) invalid_frontmatter: usize,
}

/// One empty declared choice group (zero members).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmptyGroup {
    pub(crate) value: String,
    pub(crate) label: String,
    /// Ancestor group labels, root first.
    pub(crate) ancestors: Vec<String>,
}

/// One described choice value for the print Key, in outline pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumKeyValue {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) description: String,
    /// Ancestor labels, root first. Empty for flat fields.
    pub(crate) ancestors: Vec<String>,
}

/// One Choices field for the print Key, in schema order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumKeyField {
    pub(crate) key: String,
    pub(crate) label: String,
    /// The field's how-to-choose rule, when described.
    pub(crate) rule: Option<String>,
    /// Described values only, in outline pre-order.
    pub(crate) values: Vec<AlbumKeyValue>,
}

/// One nested choice heading in an album PDF edition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumEditionGroup {
    pub(crate) value: String,
    pub(crate) label: String,
    /// Effective plain-text choice description, or `None` when undescribed
    /// or invalid. Undescribed groups render byte-identical to today.
    pub(crate) description: Option<String>,
    pub(crate) members: Vec<String>,
    pub(crate) children: Vec<AlbumEditionGroup>,
    pub(crate) depth: usize,
    /// Inclusive source-record count of this group's subtree.
    pub(crate) count: usize,
    /// Ancestor group labels, root first.
    pub(crate) ancestors: Vec<String>,
}

/// One record in edition order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlbumMember {
    pub(crate) route: String,
    pub(crate) stem: String,
    pub(crate) title: String,
    pub(crate) relative_path: PathBuf,
    pub(crate) group_value: Option<String>,
    pub(crate) group_label: Option<String>,
    /// Group labels from the outline root to this record's group, inclusive.
    pub(crate) group_path: Vec<String>,
    pub(crate) subgroup: Option<String>,
    pub(crate) needs_group: bool,
    pub(crate) density: AlbumDensity,
    /// Every typed field, including the album's structural grouping field.
    /// Track editions use this to hide their own track field while retaining
    /// other choice chips such as the album's grouping field.
    pub(crate) all_fields: Vec<AlbumField>,
    pub(crate) fields: Vec<AlbumField>,
    pub(crate) body_text: String,
    pub(crate) invalid_frontmatter: bool,
    pub(crate) hidden_keys: usize,
    /// Legacy `## Source` sections removed from this member's printed body.
    /// The masthead sums this over printed records so `-S` and
    /// Track/Record scope narrow the count.
    pub(crate) legacy_omitted: usize,
    /// Tagged `#hide` note roots in this member. Counted even under `-U`.
    pub(crate) hidden_notes: usize,
}

/// One phrase for hidden-note counts: `1 hidden note` / `N hidden notes`.
pub(crate) fn hidden_notes_phrase(count: usize) -> String {
    if count == 1 {
        "1 hidden note".to_string()
    } else {
        format!("{count} hidden notes")
    }
}

/// Restorable masthead segment shared by every record-bearing edition.
/// Hidden notes lead; legacy Source sections follow.
pub(crate) fn edition_masthead_omitted(
    hidden_notes: usize,
    legacy_sources_omitted: usize,
) -> Option<String> {
    let mut parts = Vec::new();
    if hidden_notes > 0 {
        parts.push(format!(
            "{} (-U restores)",
            hidden_notes_phrase(hidden_notes)
        ));
    }
    if legacy_sources_omitted > 0 {
        parts.push(format!(
            "{legacy_sources_omitted} legacy Source sections (-C restores)"
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Full dry-run omitted line shared by every record-bearing edition.
/// Bookkeeping counters stay here; they never reach the masthead slot.
pub(crate) fn edition_dry_run_omitted(
    hidden_notes: usize,
    legacy_sources_omitted: usize,
    hidden_keys: usize,
    walk_lines_removed: usize,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(segment) =
        edition_masthead_omitted(hidden_notes, legacy_sources_omitted)
    {
        parts.push(segment);
    }
    if hidden_keys > 0 {
        parts.push(format!("{hidden_keys} hidden keys"));
    }
    if walk_lines_removed > 0 {
        parts.push(format!("{walk_lines_removed} walk lines removed"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Engine-neutral album edition, in `[!records]` index order.
#[derive(Debug, Clone)]
pub(crate) struct AlbumEdition {
    pub(crate) album_route: String,
    pub(crate) album_stem: String,
    pub(crate) title: String,
    pub(crate) parent_crumb: String,
    pub(crate) plural: String,
    pub(crate) singular: String,
    pub(crate) tally: String,
    pub(crate) group_field: Option<String>,
    pub(crate) group_field_label: Option<String>,
    /// Every Choices field in schema order with its rule and described
    /// values. Projection selects the entries and rows a reader will meet.
    pub(crate) key_fields: Vec<AlbumKeyField>,
    pub(crate) dated_notes: bool,
    pub(crate) members: Vec<AlbumMember>,
    pub(crate) track_model: AlbumTrackModel,
    pub(crate) empty_groups: Vec<EmptyGroup>,
    pub(crate) groups: Vec<AlbumEditionGroup>,
    pub(crate) counters: AlbumCounters,
    pub(crate) sources: Vec<AlbumSource>,
    pub(crate) digest: String,
    pub(crate) intro_text: String,
    pub(crate) warnings: Vec<String>,
}

/// Source-derived track context retained with the album edition. The same
/// membership planner and member order feed `bob albums sync`.
#[derive(Debug, Clone)]
pub(crate) struct AlbumTrackModel {
    pub(crate) declaration: crate::native::albums::AlbumDeclaration,
    pub(crate) record_type: RecordType,
    pub(crate) memberships: Vec<TrackMembership>,
    /// Story order and nesting on a prose album; `None` on any other.
    pub(crate) story: Option<Story>,
}

/// One-record edition: the full album edition plus the selected index.
#[derive(Debug, Clone)]
pub(crate) struct RecordEdition {
    pub(crate) edition: AlbumEdition,
    pub(crate) record_index: usize,
}

impl RecordEdition {
    pub(crate) fn record(&self) -> &AlbumMember {
        &self.edition.members[self.record_index]
    }
}

/// Load one album edition from a single read of the album and each member.
#[allow(clippy::too_many_arguments)]
pub(crate) fn load_album_edition<L: SourceLoader>(
    store: &mut SourceStore<L>,
    bob_dir: &Path,
    album_route: &str,
    snapshot_date: NaiveDate,
    include_legacy_sources: bool,
    show_hidden: bool,
) -> Result<AlbumEdition, AlbumEditionError> {
    let stem = confined_album_route(album_route).ok_or_else(|| {
        AlbumEditionError::refuse(format!(
            "album route {album_route:?} must be a vault-root capture stem"
        ))
    })?;
    let registry = AlbumRegistry::discover_read_only(bob_dir);
    let resolution = registry.resolve_route(&stem);
    let record_type = match resolution {
        RouteResolution::AlbumValid { record_type, .. } => {
            record_type.record_type.clone()
        }
        RouteResolution::AlbumInvalid {
            paths, findings, ..
        } => {
            let first = findings.first().map_or_else(
                || "album is invalid".to_owned(),
                |finding| finding.message.clone(),
            );
            return Err(AlbumEditionError::new(
                format!("album {stem} is invalid: {first}"),
                Some(format!(
                    "run `bob albums list {stem}` for details, or `-M` to print the note as written (paths: {})",
                    paths.join(", ")
                )),
            ));
        }
        RouteResolution::DiscoveryIncomplete { errors } => {
            let first = errors
                .first()
                .cloned()
                .unwrap_or_else(|| "album discovery is incomplete".to_owned());
            return Err(AlbumEditionError::new(
                format!("album {stem} discovery is incomplete: {first}"),
                Some(format!(
                    "run `bob albums list {stem}` for details, or `-M` to print the note as written"
                )),
            ));
        }
        RouteResolution::Unclaimed { health } => {
            if matches!(health, DiscoveryHealth::Partial(_)) {
                return Err(AlbumEditionError::new(
                    format!("album {stem} discovery is incomplete"),
                    Some(format!(
                        "run `bob albums list {stem}` for details, or `-M` to print the note as written"
                    )),
                ));
            }
            return Err(AlbumEditionError::new(
                format!("{stem} is not an album"),
                Some("`-M` prints the note as written".to_owned()),
            ));
        }
    };
    let entry = registry
        .albums
        .iter()
        .find(|candidate| {
            candidate.declaration.stem.eq_ignore_ascii_case(&stem)
        })
        .cloned();
    let Some(entry) = entry else {
        return Err(AlbumEditionError::new(
            format!("{stem} is not an album"),
            Some("`-M` prints the note as written".to_owned()),
        ));
    };
    if entry.usable_type.is_none() {
        let first = entry.findings.first().map_or_else(
            || "album has no usable record type".to_owned(),
            |finding| finding.message.clone(),
        );
        return Err(AlbumEditionError::new(
            format!("album {stem} is invalid: {first}"),
            Some(format!(
                "run `bob albums list {stem}` for details, or `-M` to print the note as written"
            )),
        ));
    }

    // One read of the album through the shared store.
    let album_relative = PathBuf::from(entry.declaration.path.clone());
    let (album_canonical, album_bytes) = store
        .read_vault_relative(&album_relative, SourceRead::SUBJECT)
        .map_err(|message| {
            AlbumEditionError::new(
                format!("album {stem} could not be read: {message}"),
                Some("`-M` prints the note as written".to_owned()),
            )
        })?;
    let album_text = String::from_utf8_lossy(&album_bytes).into_owned();
    if let Some(expected) = entry.contents.as_deref()
        && expected != album_text
    {
        // One re-read through the backing loader before refusing, covering a
        // rename or write race. The store cache stays immutable.
        let reread = store
            .loader()
            .load(&album_canonical)
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let _ = reread;
        return Err(AlbumEditionError::refuse(
            "album changed while reading; rerun",
        ));
    }
    let declaration = parse_album_declaration(&album_relative, &album_text)
        .ok_or_else(|| {
            AlbumEditionError::new(
                format!("{stem} is not an album"),
                Some("`-M` prints the note as written".to_owned()),
            )
        })?;
    let Some(schema_type) = declaration.record_type.clone() else {
        let detail = declaration.schema_diagnostic.as_ref().map_or_else(
            || "invalid record schema".to_owned(),
            |d| d.message.clone(),
        );
        return Err(AlbumEditionError::new(
            format!("album {stem} has an invalid schema: {detail}"),
            Some(format!(
                "run `bob albums list {stem}` for details, or `-M` to print the note as written"
            )),
        ));
    };
    // Prefer the registry-resolved type so the edition matches `bob albums`;
    // the store-derived declaration supplies titles and nouns.
    let _ = record_type;
    let record_type = schema_type;

    let plural = resolved_plural(&declaration);
    let singular = resolved_singular(&declaration);
    let parent_crumb = parent_display_crumb(store, &entry, &declaration);

    // Membership: one shared listing, then one store read per member.
    let listing = list_folder_candidates(store.vault_root(), &stem);
    if !listing.present {
        let message = listing
            .unusable_message
            .clone()
            .unwrap_or_else(|| format!("record folder {stem:?} is missing"));
        return Err(AlbumEditionError::new(
            format!("album {stem} folder could not be read: {message}"),
            Some("`-M` prints the note as written".to_owned()),
        ));
    }
    if !listing.diagnostics.is_empty() || listing.create_refusal.is_some() {
        let first = listing.diagnostics.first().map_or_else(
            || {
                listing.create_refusal.clone().unwrap_or_else(|| {
                    "record folder could not be read".to_owned()
                })
            },
            |d| d.message.clone(),
        );
        return Err(AlbumEditionError::new(
            format!("album {stem} folder could not be read: {first}"),
            Some("`-M` prints the note as written".to_owned()),
        ));
    }

    let mut indexed: Vec<IndexedRecord> = Vec::new();
    let mut member_texts: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut member_sha: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut invalid_frontmatter = 0usize;
    let mut warnings: Vec<String> = Vec::new();
    for candidate in &listing.candidates {
        let relative = candidate.relative_path.clone();
        let read = store.read_vault_relative(
            &relative,
            SourceRead::Content(ContentRole::Member),
        );
        let bytes = match read {
            Ok((_, bytes)) => bytes,
            Err(_) => {
                // One re-list covers a rename race.
                let relisted =
                    list_folder_candidates(store.vault_root(), &stem);
                let still_listed = relisted
                    .candidates
                    .iter()
                    .any(|item| item.relative_path == relative);
                if !still_listed {
                    return Err(AlbumEditionError::refuse(format!(
                        "album {stem} changed while reading; rerun"
                    )));
                }
                match store.read_vault_relative(
                    &relative,
                    SourceRead::Content(ContentRole::Member),
                ) {
                    Ok((_, bytes)) => bytes,
                    Err(message) => {
                        return Err(AlbumEditionError::new(
                            format!(
                                "album {stem} member {} could not be read: {message}",
                                relative.display()
                            ),
                            Some(
                                "`-M` prints the note as written".to_owned(),
                            ),
                        ));
                    }
                }
            }
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        member_sha.insert(relative.clone(), sha256_hex(&bytes));
        let stem_of_member = candidate.stem.clone();
        let record =
            staged_record(relative.clone(), stem_of_member.clone(), &text);
        let is_invalid_yaml = record
            .diagnostics
            .iter()
            .any(|d| d.message.contains("could not parse YAML"));
        let has_title = record.title.is_some();
        if is_invalid_yaml || !has_title {
            // Keep the member with a humanized-stem title fallback, matching
            // GroupingRecord::from_indexed.
            invalid_frontmatter += usize::from(is_invalid_yaml);
            if is_invalid_yaml {
                warnings.push(format!(
                    "{} has invalid frontmatter; kept with a stem title",
                    relative.display()
                ));
            }
        }
        member_texts.insert(relative, text);
        indexed.push(record);
    }
    // Members the folder listing could not decode as files stay visible as
    // structural members through the unreadable path.
    for note in listing.unreadable {
        let relative = note.relative_path.clone();
        let Ok((_, bytes)) = store.read_vault_relative(
            &relative,
            SourceRead::Content(ContentRole::Member),
        ) else {
            return Err(AlbumEditionError::new(
                format!(
                    "album {stem} member {} could not be read",
                    relative.display()
                ),
                Some("`-M` prints the note as written".to_owned()),
            ));
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        member_sha.insert(relative.clone(), sha256_hex(&bytes));
        member_texts.insert(relative.clone(), text.clone());
        let staged = staged_record(relative.clone(), note.stem.clone(), &text);
        indexed.push(staged);
    }

    build_edition(
        &stem,
        &declaration,
        &record_type,
        &plural,
        &singular,
        &parent_crumb,
        &album_text,
        &album_relative,
        &album_bytes,
        entry.prose_ready(),
        indexed,
        member_texts,
        member_sha,
        invalid_frontmatter,
        warnings,
        snapshot_date,
        include_legacy_sources,
        show_hidden,
    )
}

fn parent_stem(
    entry: &crate::native::albums::registry::AlbumEntry,
    declaration: &crate::native::albums::AlbumDeclaration,
) -> String {
    if entry.breadcrumb.len() >= 2 {
        return entry.breadcrumb[entry.breadcrumb.len() - 2].clone();
    }
    if let Some(raw) = declaration.parent.as_deref() {
        let trimmed = raw.trim().trim_matches('"');
        let inner = trimmed
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
            .unwrap_or(trimmed);
        let (target, _) = inner.split_once('|').unwrap_or((inner, ""));
        let base = target.split('/').next_back().unwrap_or(target);
        let base = base.split('#').next().unwrap_or(base);
        if !base.trim().is_empty() {
            return base.trim().to_owned();
        }
    }
    entry.owner.clone().unwrap_or_default()
}

fn parent_display_crumb<
    L: crate::native::highlights_ref::note_snapshot::classify::SourceLoader,
>(
    store: &mut crate::native::highlights_ref::note_snapshot::classify::SourceStore<
        L,
    >,
    entry: &crate::native::albums::registry::AlbumEntry,
    declaration: &crate::native::albums::AlbumDeclaration,
) -> String {
    let stem = parent_stem(entry, declaration);
    if stem.trim().is_empty() {
        return stem;
    }
    // When the crumb is an area or project, use that note's display title.
    // Reuse the title rule that area and project snapshots already use
    // (frontmatter `title`, then first H1, then humanized stem).
    let relative = std::path::PathBuf::from(format!(
        "{}.md",
        stem.trim().trim_matches(|ch| ch == '[' || ch == ']')
    ));
    let Ok((_, bytes)) =
        store.read_vault_relative(&relative, SourceRead::Lookup)
    else {
        return humanized_parent_title(&stem);
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if let Some(title) = parent_frontmatter_title(&text)
        && !title.trim().is_empty()
    {
        return title;
    }
    if let Some(heading) = parent_first_h1(&text) {
        return heading;
    }
    humanized_parent_title(&stem)
}

fn humanized_parent_title(stem: &str) -> String {
    let base = stem
        .rsplit('/')
        .next()
        .unwrap_or(stem)
        .split('#')
        .next()
        .unwrap_or(stem);
    crate::native::ref_library::migrate_zorg::titleize_id(base.trim())
}

fn parent_frontmatter_title(text: &str) -> Option<String> {
    use crate::native::projects::{frontmatter_value, parse_frontmatter};
    let frontmatter = parse_frontmatter(text)?;
    let raw = frontmatter_value(&frontmatter, "title")?;
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

fn parent_first_h1(text: &str) -> Option<String> {
    use crate::native::albums::projection::frontmatter_line_count;
    let lines: Vec<&str> = text.lines().collect();
    let skip = frontmatter_line_count(&lines);
    let mut in_fence: Option<crate::native::markdown::MarkdownFence> = None;
    for line in lines.iter().skip(skip) {
        if let Some(marker) = in_fence {
            if crate::native::markdown::closes_fence(line, marker) {
                in_fence = None;
            }
            continue;
        }
        if let Some(marker) = crate::native::markdown::fence_marker(line) {
            in_fence = Some(marker);
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("# ") {
            let title = trimmed[2..].trim();
            if !title.is_empty() {
                return Some(title.to_string());
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_edition(
    stem: &str,
    declaration: &crate::native::albums::AlbumDeclaration,
    record_type: &RecordType,
    plural: &str,
    singular: &str,
    parent_crumb: &str,
    album_text: &str,
    album_relative: &Path,
    album_bytes: &[u8],
    prose_ready: bool,
    indexed: Vec<IndexedRecord>,
    member_texts: BTreeMap<PathBuf, String>,
    member_sha: BTreeMap<PathBuf, String>,
    invalid_frontmatter: usize,
    warnings: Vec<String>,
    snapshot_date: NaiveDate,
    include_legacy_sources: bool,
    show_hidden: bool,
) -> Result<AlbumEdition, AlbumEditionError> {
    let fields = &record_type.fields;
    let grouping_records = indexed
        .iter()
        .map(GroupingRecord::from_indexed)
        .collect::<Vec<_>>();
    let story = Story::of(declaration, prose_ready, &grouping_records);
    let grouping = group_album_records(
        declaration,
        fields,
        &grouping_records,
        story.as_ref(),
    );
    let effective_group_field = declaration
        .index_group_by
        .clone()
        .or_else(|| grouping.group_field.clone());
    let group_field_label = effective_group_field.as_ref().and_then(|key| {
        fields
            .iter()
            .find(|field| &field.key == key)
            .map(|field| field.label.clone())
    });
    let subgroup_field_label = declaration
        .index_by
        .as_deref()
        .and_then(|key| fields.iter().find(|field| field.key == key))
        .map_or_else(
            || declaration.index_by.clone().unwrap_or_default(),
            |field| field.label.clone(),
        );
    // Featured fields are album-wide: Text, non-list, no suggest, longest
    // value across members at least 80 chars.
    let featured_keys = featured_field_keys(fields, &indexed, story.is_some());
    // Edition order equals the `[!records]` row order.
    let ordered = edition_order(&grouping, &grouping_records);
    let nouns = RecordNouns { singular, plural };
    let tally = tally_text(&nouns, &grouping, ordered.len());
    let empty_groups =
        empty_declared_groups(fields, &effective_group_field, &grouping);
    let group_descriptions: HashMap<String, String> = effective_group_field
        .as_ref()
        .and_then(|key| fields.iter().find(|field| &field.key == key))
        .map(|field| match &field.kind {
            FieldKind::Choices(choices) => choices
                .iter()
                .filter_map(|choice| {
                    effective_description(choice.description.as_deref()).map(
                        |description| {
                            (choice.value.clone(), description.to_owned())
                        },
                    )
                })
                .collect(),
            _ => HashMap::new(),
        })
        .unwrap_or_default();
    let key_fields = edition_key_fields(fields);
    let mut edition_groups: Vec<AlbumEditionGroup> = index_groups(&grouping)
        .into_iter()
        .map(|group| edition_group(group, &group_descriptions, 0, &[]))
        .collect();
    if let Some(needs) = index_needs(&grouping) {
        let mut group = edition_group(needs, &group_descriptions, 0, &[]);
        group.value = "__needs".to_owned();
        group.description = None;
        edition_groups.push(group);
    }

    let mut members: Vec<AlbumMember> = Vec::new();
    let mut occupied_values = Vec::new();
    for group in index_groups(&grouping) {
        collect_group_values(group, &mut occupied_values);
    }
    let mut counters = AlbumCounters {
        records: ordered.len(),
        occupied_groups: occupied_values.len(),
        declared_groups: declared_choice_count(fields, &effective_group_field),
        empty_groups: empty_groups.len(),
        needs: index_needs(&grouping).map_or(0, |needs| needs.members.len()),
        invalid_frontmatter,
        ..Default::default()
    };
    let mut hidden_total = 0usize;
    let mut walk_total = 0usize;
    let mut legacy_total = 0usize;
    let mut full = 0usize;
    let mut row = 0usize;
    let mut bare = 0usize;

    // Index records by stem for order lookup.
    let by_path: HashMap<String, &IndexedRecord> = indexed
        .iter()
        .map(|record| {
            (
                record.relative_path.to_string_lossy().replace('\\', "/"),
                record,
            )
        })
        .collect();
    for grouping_record in &ordered {
        let key = grouping_record.path.clone();
        let Some(indexed_record) = by_path.get(&key) else {
            continue;
        };
        let relative = indexed_record.relative_path.clone();
        let raw_text = member_texts.get(&relative).cloned().unwrap_or_default();
        let hidden =
            crate::native::markdown::hidden_notes::hide_record_notes(&raw_text);
        let chrome_source = if show_hidden {
            raw_text.as_str()
        } else {
            hidden.text.as_str()
        };
        let chrome = record_chrome(chrome_source, stem, include_legacy_sources);
        walk_total += chrome.walk_lines_removed;
        legacy_total += chrome.legacy_omitted;
        hidden_total += hidden_key_count(indexed_record, fields);
        let all_typed = classify_member_fields(
            indexed_record,
            fields,
            &featured_keys,
            None,
            snapshot_date,
            stem,
            story.is_some(),
        );
        let typed = all_typed
            .iter()
            .filter(|field| {
                Some(field.key.as_str()) != effective_group_field.as_deref()
            })
            .cloned()
            .collect::<Vec<_>>();
        let has_featured = typed.iter().any(|field| {
            matches!(
                field.display,
                FieldDisplay::Featured { .. }
                    | FieldDisplay::FeaturedStub
                    | FieldDisplay::Cue { .. }
            )
        });
        let has_body = !chrome.body_text.trim().is_empty();
        let has_displayable = !typed.is_empty() || hidden.hidden > 0;
        let density = if has_featured || has_body {
            full += 1;
            AlbumDensity::Full
        } else if has_displayable {
            row += 1;
            AlbumDensity::Row
        } else {
            bare += 1;
            AlbumDensity::Bare
        };
        let (group_value, group_label, subgroup, needs_group) =
            member_group_membership(
                &grouping,
                grouping_record,
                declaration.index_by.as_deref(),
                &subgroup_field_label,
            );
        let slash = relative.to_string_lossy().replace('\\', "/");
        let route = slash
            .strip_suffix(".md")
            .or_else(|| slash.strip_suffix(".MD"))
            .unwrap_or(&key)
            .to_owned();
        let group_path = if needs_group {
            group_label_path(&edition_groups, "__needs")
        } else {
            group_value
                .as_deref()
                .map(|value| group_label_path(&edition_groups, value))
                .unwrap_or_default()
        };
        members.push(AlbumMember {
            route,
            stem: indexed_record.stem.clone(),
            title: grouping_record.title.clone(),
            relative_path: relative,
            group_value,
            group_label,
            group_path,
            subgroup,
            needs_group,
            density,
            all_fields: all_typed,
            fields: typed,
            body_text: chrome.body_text,
            invalid_frontmatter: indexed_record
                .diagnostics
                .iter()
                .any(|d| d.message.contains("could not parse YAML")),
            hidden_keys: hidden_key_count(indexed_record, fields),
            legacy_omitted: chrome.legacy_omitted,
            hidden_notes: hidden.hidden,
        });
    }
    counters.full = full;
    counters.row = row;
    counters.bare = bare;
    counters.hidden_keys = hidden_total;
    counters.walk_lines_removed = walk_total;
    counters.legacy_sources_omitted = legacy_total;

    let intro = album_intro(
        album_text,
        stem,
        &plural_string(plural, stem),
        &record_type.id,
        album_relative,
    )?;
    walk_total = intro.walk_lines_removed;
    counters.walk_lines_removed += walk_total;

    let sources = edition_sources(stem, &sha256_hex(album_bytes), &member_sha);
    let digest = edition_digest(&sources);

    let track_fields = effective_track_fields(declaration)
        .into_iter()
        .filter(|field| !declaration.is_outline_held(&field.key))
        .collect::<Vec<_>>();
    let track_order = story.as_ref().map_or_else(
        || {
            crate::native::albums::walk::album_walk_order(
                declaration,
                &grouping_records,
            )
        },
        Story::paths,
    );
    let track_memberships = project_track_membership(
        declaration,
        &track_fields,
        &grouping_records,
        &track_order,
    );

    Ok(AlbumEdition {
        album_route: stem.to_owned(),
        album_stem: stem.to_owned(),
        title: declaration.title.clone(),
        parent_crumb: parent_crumb.to_owned(),
        plural: plural.to_owned(),
        singular: singular.to_owned(),
        tally,
        group_field: effective_group_field,
        group_field_label,
        key_fields,
        dated_notes: record_type.dated_notes,
        members,
        track_model: AlbumTrackModel {
            declaration: declaration.clone(),
            record_type: record_type.clone(),
            memberships: track_memberships,
            story,
        },
        empty_groups,
        groups: edition_groups,
        counters,
        sources,
        digest,
        intro_text: intro.text,
        warnings,
    })
}

fn plural_string(plural: &str, _stem: &str) -> String {
    plural.to_owned()
}

fn edition_order(
    grouping: &RecordGrouping,
    all: &[GroupingRecord],
) -> Vec<GroupingRecord> {
    if grouping.group_field.is_none() {
        let mut ungrouped = all.to_vec();
        ungrouped.sort_by(crate::native::albums::grouping::title_order);
        // Match render_callout: ungrouped order is title then path.
        return grouping.ungrouped.clone();
    }
    // render_callout uses index_headings when present.
    if let Some(headings) = &grouping.index_headings {
        let mut ordered = Vec::new();
        for group in &headings.groups {
            extend_group_members(group, &mut ordered);
        }
        if let Some(needs) = &headings.needs {
            ordered.extend(needs.members.iter().cloned());
        }
        return ordered;
    }
    let mut ordered = Vec::new();
    for group in &grouping.groups {
        extend_group_members(group, &mut ordered);
    }
    if let Some(needs) = &grouping.needs {
        ordered.extend(needs.members.iter().cloned());
    }
    ordered
}

fn extend_group_members(group: &RecordGroup, output: &mut Vec<GroupingRecord>) {
    output.extend(group.members.iter().cloned());
    for child in &group.children {
        extend_group_members(child, output);
    }
}

fn index_groups(grouping: &RecordGrouping) -> Vec<&RecordGroup> {
    grouping.index_headings.as_ref().map_or_else(
        || grouping.groups.iter().collect(),
        |headings| headings.groups.iter().collect(),
    )
}

fn index_needs(grouping: &RecordGrouping) -> Option<&RecordGroup> {
    grouping
        .index_headings
        .as_ref()
        .map_or(grouping.needs.as_ref(), |headings| headings.needs.as_ref())
}

fn collect_group_values(group: &RecordGroup, output: &mut Vec<String>) {
    output.push(group.value.clone());
    for child in &group.children {
        collect_group_values(child, output);
    }
}

fn edition_group(
    group: &RecordGroup,
    descriptions: &HashMap<String, String>,
    depth: usize,
    ancestors: &[String],
) -> AlbumEditionGroup {
    let members = group
        .members
        .iter()
        .map(|member| {
            member
                .path
                .strip_suffix(".md")
                .or_else(|| member.path.strip_suffix(".MD"))
                .unwrap_or(&member.path)
                .to_owned()
        })
        .collect::<Vec<_>>();
    let mut child_ancestors = ancestors.to_vec();
    child_ancestors.push(group.label.clone());
    let children = group
        .children
        .iter()
        .map(|child| {
            edition_group(child, descriptions, depth + 1, &child_ancestors)
        })
        .collect::<Vec<_>>();
    let count =
        members.len() + children.iter().map(|child| child.count).sum::<usize>();
    AlbumEditionGroup {
        value: group.value.clone(),
        label: group.label.clone(),
        description: descriptions.get(&group.value).cloned(),
        members,
        children,
        depth,
        count,
        ancestors: ancestors.to_vec(),
    }
}

fn group_label_path(groups: &[AlbumEditionGroup], value: &str) -> Vec<String> {
    fn walk(
        groups: &[AlbumEditionGroup],
        value: &str,
        path: &mut Vec<String>,
    ) -> bool {
        for group in groups {
            path.push(group.label.clone());
            if group.value == value || walk(&group.children, value, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    walk(groups, value, &mut path);
    path
}

fn declared_choice_count(
    fields: &[RecordField],
    group_field: &Option<String>,
) -> usize {
    let Some(key) = group_field else {
        return 0;
    };
    let Some(field) = fields.iter().find(|field| &field.key == key) else {
        return 0;
    };
    match &field.kind {
        FieldKind::Choices(choices) => choices.len(),
        _ => 0,
    }
}

/// Every Choices field in schema order with its rule and described
/// values in outline pre-order. List fields cannot nest, so a failed
/// outline falls back to declaration order without crumbs.
fn edition_key_fields(fields: &[RecordField]) -> Vec<AlbumKeyField> {
    let mut key_fields = Vec::new();
    for field in fields {
        let FieldKind::Choices(choices) = &field.kind else {
            continue;
        };
        let rule = effective_description(field.description.as_deref())
            .map(str::to_owned);
        let outline =
            ChoiceOutline::build(&field.key, choices, field.list).ok();
        let ordered: Vec<(String, String, Vec<String>)> = match &outline {
            Some(outline) => outline
                .preorder()
                .iter()
                .map(|node| {
                    let ancestors = outline
                        .ancestors(&node.key)
                        .into_iter()
                        .map(|ancestor| ancestor.label.clone())
                        .collect();
                    (node.key.clone(), node.label.clone(), ancestors)
                })
                .collect(),
            None => choices
                .iter()
                .map(|choice| {
                    (choice.value.clone(), choice.label.clone(), Vec::new())
                })
                .collect(),
        };
        let by_value: HashMap<&str, &RecordChoice> = choices
            .iter()
            .map(|choice| (choice.value.as_str(), choice))
            .collect();
        let values = ordered
            .into_iter()
            .filter_map(|(value, label, ancestors)| {
                let choice = by_value.get(value.as_str())?;
                let description =
                    effective_description(choice.description.as_deref())?;
                Some(AlbumKeyValue {
                    value,
                    label,
                    description: description.to_owned(),
                    ancestors,
                })
            })
            .collect::<Vec<_>>();
        key_fields.push(AlbumKeyField {
            key: field.key.clone(),
            label: field.label.clone(),
            rule,
            values,
        });
    }
    key_fields
}

fn empty_declared_groups(
    fields: &[RecordField],
    group_field: &Option<String>,
    grouping: &RecordGrouping,
) -> Vec<EmptyGroup> {
    let Some(key) = group_field else {
        return Vec::new();
    };
    let Some(field) = fields.iter().find(|field| &field.key == key) else {
        return Vec::new();
    };
    let FieldKind::Choices(choices) = &field.kind else {
        return Vec::new();
    };
    let outline = ChoiceOutline::build(&field.key, choices, field.list).ok();
    // Occupied values come from the edition's heading groups.
    let mut occupied = Vec::new();
    for group in index_groups(grouping) {
        collect_group_values(group, &mut occupied);
    }
    if let Some(needs) = index_needs(grouping) {
        occupied.push(needs.value.clone());
    }
    choices
        .iter()
        .filter(|choice| !occupied.contains(&choice.value))
        .map(|choice| EmptyGroup {
            value: choice.value.clone(),
            label: choice.label.clone(),
            ancestors: outline
                .as_ref()
                .map(|outline| {
                    outline
                        .ancestors(&choice.value)
                        .into_iter()
                        .map(|node| node.label.clone())
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

fn hidden_key_count(record: &IndexedRecord, fields: &[RecordField]) -> usize {
    let schema_keys: Vec<&str> =
        fields.iter().map(|field| field.key.as_str()).collect();
    record
        .fields
        .iter()
        .filter(|entry| {
            if IDENTITY_FIELD_NAMES.contains(&entry.key.as_str()) {
                return entry.key != "created";
            }
            !schema_keys.contains(&entry.key.as_str())
        })
        .count()
}

fn member_group_membership(
    grouping: &RecordGrouping,
    member: &GroupingRecord,
    index_by: Option<&str>,
    index_by_label: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    // Search heading groups first (index_headings when present), then the
    // tally groups, then needs.
    let mut search_groups = Vec::new();
    for group in index_groups(grouping) {
        collect_group_refs(group, false, &mut search_groups);
    }
    if let Some(needs) = index_needs(grouping) {
        search_groups.push((needs, true));
    }
    for (group, is_needs) in search_groups {
        if group.members.iter().any(|item| item.path == member.path) {
            let subgroup = group
                .subgroups
                .iter()
                .find(|sub| {
                    sub.members.iter().any(|item| item.path == member.path)
                })
                .map(|sub| {
                    if sub.missing {
                        let field = if index_by_label.is_empty() {
                            index_by.unwrap_or_else(|| {
                                grouping
                                    .group_field
                                    .as_deref()
                                    .unwrap_or("value")
                            })
                        } else {
                            index_by_label
                        };
                        format!("No {field}")
                    } else {
                        sub.display.clone()
                    }
                });
            // Missing subgroup display uses "No <field>" per the edition
            // rule; grouping stores MISSING_SUBGROUP ("—") internally for
            // legacy callers, but the edition never surfaces it.
            let subgroup = subgroup.map(|display| {
                if display == MISSING_SUBGROUP {
                    let field = if index_by_label.is_empty() {
                        index_by.unwrap_or_else(|| {
                            grouping.group_field.as_deref().unwrap_or("value")
                        })
                    } else {
                        index_by_label
                    };
                    format!("No {field}")
                } else {
                    display
                }
            });
            return (
                Some(group.value.clone()),
                Some(group.label.clone()),
                subgroup,
                is_needs,
            );
        }
    }
    (None, None, None, false)
}

fn collect_group_refs<'a>(
    group: &'a RecordGroup,
    is_needs: bool,
    output: &mut Vec<(&'a RecordGroup, bool)>,
) {
    output.push((group, is_needs));
    for child in &group.children {
        collect_group_refs(child, false, output);
    }
}

/// The provenance an album edition hashes: the album note first, then every
/// member sorted by its vault-relative path. The version store recomputes a
/// kept album's digest from this same list.
pub(crate) fn edition_sources(
    stem: &str,
    album_sha256: &str,
    member_sha: &BTreeMap<PathBuf, String>,
) -> Vec<AlbumSource> {
    let mut sources = vec![AlbumSource {
        route: stem.to_owned(),
        sha256: album_sha256.to_owned(),
    }];
    // A BTreeMap iterates in path order, the order the digest has always used.
    for (path, sha) in member_sha {
        let slash = path.to_string_lossy().replace('\\', "/");
        let route = slash
            .strip_suffix(".md")
            .or_else(|| slash.strip_suffix(".MD"))
            .unwrap_or_default()
            .to_owned();
        sources.push(AlbumSource {
            route,
            sha256: sha.clone(),
        });
    }
    sources
}

/// The `bob-album-edition-v1` composite digest over [`edition_sources`].
pub(crate) fn edition_digest(sources: &[AlbumSource]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bob-album-edition-v1\n");
    for source in sources {
        hasher.update(source.route.as_bytes());
        hasher.update(b"\t");
        hasher.update(source.sha256.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

struct IntroResult {
    text: String,
    walk_lines_removed: usize,
}

fn list_marker_prefix(line: &str) -> Option<(&str, &str)> {
    let indent = line.len() - line.trim_start().len();
    let trimmed = &line[indent..];
    let bytes = trimmed.as_bytes();
    let marker_end = match bytes.first().copied()? {
        b'-' | b'*' | b'+'
            if bytes.get(1).is_some_and(u8::is_ascii_whitespace) =>
        {
            1
        }
        b'0'..=b'9' => {
            let digits_end = bytes
                .iter()
                .position(|byte| !byte.is_ascii_digit())
                .unwrap_or(bytes.len());
            if !matches!(bytes.get(digits_end), Some(b'.' | b')'))
                || !bytes
                    .get(digits_end + 1)
                    .is_some_and(u8::is_ascii_whitespace)
            {
                return None;
            }
            digits_end + 1
        }
        _ => return None,
    };
    let after_marker = &trimmed[marker_end..];
    let whitespace = after_marker
        .bytes()
        .take_while(u8::is_ascii_whitespace)
        .count();
    let prefix_end = indent + marker_end + whitespace;
    Some((&line[..prefix_end], &line[prefix_end..]))
}

fn block_line_prefix(line: &str) -> Option<(&str, &str)> {
    if let Some(prefix) = list_marker_prefix(line) {
        return Some(prefix);
    }
    let indent = line.len() - line.trim_start().len();
    let trimmed = &line[indent..];
    let marker_end = match trimmed.as_bytes().first().copied()? {
        b'>' => {
            let after_marker = &trimmed[1..];
            1 + after_marker
                .bytes()
                .take_while(u8::is_ascii_whitespace)
                .count()
        }
        b'|' => {
            let after_marker = &trimmed[1..];
            1 + after_marker
                .bytes()
                .take_while(u8::is_ascii_whitespace)
                .count()
        }
        _ => return None,
    };
    let prefix_end = indent + marker_end;
    Some((&line[..prefix_end], &line[prefix_end..]))
}

fn indented_continuation_prefix(line: &str) -> Option<(&str, &str)> {
    let indent = line.len() - line.trim_start().len();
    (indent >= 2).then(|| (&line[..indent], &line[indent..]))
}

fn album_intro(
    album_text: &str,
    album_stem: &str,
    plural: &str,
    noun: &str,
    album_relative: &Path,
) -> Result<IntroResult, AlbumEditionError> {
    use crate::native::albums::index::records_spec;
    let lines: Vec<&str> = album_text.lines().collect();
    let skip_front = frontmatter_line_count(&lines);
    let owned = owned_regions(
        &records_spec(&album_text_tally_placeholder(album_text)),
        album_text,
    )
    .map_err(|damage| {
        AlbumEditionError::new(
            format!(
                "album {album_stem} has a damaged Records region (line {}): {}",
                damage.line, damage.message
            ),
            Some("`-M` prints the note as written".to_owned()),
        )
    })?;
    if owned.len() > 1 {
        return Err(AlbumEditionError::new(
            format!(
                "album {album_stem} has a damaged Records region: multiple [!records] regions"
            ),
            Some("`-M` prints the note as written".to_owned()),
        ));
    }
    let owned_lines: std::collections::HashSet<usize> = owned
        .first()
        .map(|region| (region.start_line..=region.end_line).collect())
        .unwrap_or_default();
    let intro_line = render_intro(plural, album_stem);
    let _ = album_relative;
    let mut open: Option<crate::native::markdown::MarkdownFence> = None;
    let mut kept: Vec<String> = Vec::new();
    let mut walk_lines_removed = 0usize;
    for (number, line) in lines.iter().enumerate().skip(skip_front) {
        let one_based = number + 1;
        if owned_lines.contains(&one_based) {
            continue;
        }
        if let Some(marker) = open {
            kept.push((*line).to_owned());
            if closes_fence(line, marker) {
                open = None;
            }
            continue;
        }
        if let Some(marker) = fence_marker(line) {
            kept.push((*line).to_owned());
            open = Some(marker);
            continue;
        }
        if line.trim() == intro_line.trim() {
            continue;
        }
        if list_marker_prefix(line)
            .is_some_and(|(_, content)| content.trim() == intro_line.trim())
        {
            continue;
        }
        if is_walk_or_nav_line(line, album_stem) {
            walk_lines_removed += 1;
            continue;
        }
        // Legacy album intro chrome: a `Schema:` line keyed to this album's
        // noun. Ignore trailing whitespace and a trailing period.
        if is_schema_chrome_line(line, noun) {
            walk_lines_removed += 1;
            continue;
        }
        kept.push((*line).to_owned());
    }
    // Teaching sentences inside paragraphs, keyed to this album's stem.
    // Removes only whole sentences; drops a paragraph left empty.
    let mut filtered: Vec<String> = Vec::new();
    let mut index = 0;
    let mut previous_was_block = false;
    let mut fence_open = None;
    while index < kept.len() {
        let line = &kept[index];
        if let Some(marker) = fence_open {
            filtered.push(line.clone());
            if closes_fence(line, marker) {
                fence_open = None;
            }
            index += 1;
            previous_was_block = false;
            continue;
        }
        if let Some(marker) = fence_marker(line) {
            filtered.push(line.clone());
            fence_open = Some(marker);
            index += 1;
            previous_was_block = false;
            continue;
        }
        if line.trim().is_empty() || is_heading_line(line) {
            filtered.push(line.clone());
            index += 1;
            previous_was_block = false;
            continue;
        }
        if let Some((prefix, content)) = block_line_prefix(line).or_else(|| {
            previous_was_block
                .then(|| indented_continuation_prefix(line))
                .flatten()
        }) {
            let (cleaned, removed) =
                strip_teaching_sentences(content, album_stem);
            walk_lines_removed += removed;
            if !cleaned.trim().is_empty() {
                filtered.push(format!("{prefix}{cleaned}"));
            }
            index += 1;
            previous_was_block = true;
            continue;
        }
        // Collect one plain-prose paragraph. Block lines end it so Markdown
        // list, quote, callout, and table structure stays intact.
        let mut end = index;
        while end < kept.len()
            && !kept[end].trim().is_empty()
            && !is_heading_line(&kept[end])
            && fence_marker(&kept[end]).is_none()
            && block_line_prefix(&kept[end]).is_none()
        {
            end += 1;
        }
        let paragraph = kept[index..end].join(" ");
        let (cleaned, removed) =
            strip_teaching_sentences(&paragraph, album_stem);
        walk_lines_removed += removed;
        if cleaned.trim().is_empty() {
            // Drop a paragraph left empty; the surrounding blanks collapse
            // in the final trim.
        } else if end - index == 1 {
            // Single-line paragraph keeps its original shape when only
            // sentences were removed.
            filtered.push(cleaned);
        } else {
            filtered.push(cleaned);
        }
        index = end;
        previous_was_block = false;
    }
    kept = filtered;
    // An empty `## Records` heading whose `[!records]` region was already
    // removed. Drop it when its section holds only blanks until the next
    // H1/H2 or EOF.
    let mut without_empty_records: Vec<String> = Vec::new();
    let mut heading_index = 0;
    while heading_index < kept.len() {
        if is_records_heading(&kept[heading_index])
            && heading_section_is_empty(&kept, heading_index)
        {
            walk_lines_removed += 1;
            heading_index += 1;
            continue;
        }
        without_empty_records.push(kept[heading_index].clone());
        heading_index += 1;
    }
    kept = without_empty_records;
    while kept.first().is_some_and(|line| line.trim().is_empty()) {
        kept.remove(0);
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    Ok(IntroResult {
        text: kept.join("\n"),
        walk_lines_removed,
    })
}

fn is_schema_chrome_line(line: &str, noun: &str) -> bool {
    let trimmed = line.trim();
    let expected = format!("Schema: `bob records show {noun}`");
    // Ignore trailing whitespace and a single trailing period.
    let mut candidate = trimmed.trim_end();
    if let Some(stripped) = candidate.strip_suffix('.') {
        // Only strip a period that follows the closing backtick.
        if stripped.trim_end().ends_with('`') {
            candidate = stripped.trim_end();
        }
    }
    candidate == expected
}

fn is_heading_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('#') {
        return false;
    }
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    trimmed[hashes..].starts_with([' ', '\t'])
}

fn is_records_heading(line: &str) -> bool {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("##")
        && !rest.starts_with('#')
    {
        return rest.trim() == "Records";
    }
    false
}

fn heading_section_is_empty(kept: &[String], heading: usize) -> bool {
    let mut index = heading + 1;
    while index < kept.len() {
        let line = kept[index].trim();
        if line.is_empty() {
            index += 1;
            continue;
        }
        if is_heading_line(&kept[index]) {
            // Next H1/H2 (or any heading) ends the section; H3+ also ends
            // it for the Records case since Records is H2.
            return true;
        }
        return false;
    }
    true
}

fn strip_teaching_sentences(paragraph: &str, stem: &str) -> (String, usize) {
    let sentences = split_sentences(paragraph);
    let mut kept_sentences = Vec::new();
    let mut removed = 0usize;
    for sentence in sentences {
        if is_teaching_sentence(&sentence, stem) {
            removed += 1;
        } else {
            kept_sentences.push(sentence);
        }
    }
    (kept_sentences.join(" "), removed)
}

fn split_sentences(paragraph: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut in_backtick = false;
    let mut bracket_depth = 0usize;
    let mut index = 0usize;
    while index < paragraph.len() {
        let Some(ch) = paragraph[index..].chars().next() else {
            break;
        };
        let char_len = ch.len_utf8();
        if ch == '`' {
            in_backtick = !in_backtick;
        } else if !in_backtick && paragraph[index..].starts_with("[[") {
            bracket_depth += 1;
            index += 1;
        } else if !in_backtick
            && bracket_depth > 0
            && paragraph[index..].starts_with("]]")
        {
            bracket_depth -= 1;
            index += 1;
        } else if !in_backtick && bracket_depth == 0 && ch == '.' {
            let next = paragraph[index + char_len..].chars().next();
            match next {
                None => {
                    let sentence = paragraph[start..=index].trim().to_string();
                    if !sentence.is_empty() {
                        sentences.push(sentence);
                    }
                    start = index + char_len;
                }
                Some(' ') | Some('\t') | Some('\n') => {
                    // Period followed by whitespace ends a sentence when
                    // outside code and wikilinks.
                    let sentence = paragraph[start..=index].trim().to_string();
                    if !sentence.is_empty() {
                        sentences.push(sentence);
                    }
                    // Skip the whitespace after the period.
                    let mut next_index = index + char_len;
                    while let Some(space) =
                        paragraph[next_index..].chars().next()
                    {
                        if !matches!(space, ' ' | '\t' | '\n') {
                            break;
                        }
                        next_index += space.len_utf8();
                    }
                    start = next_index;
                    index = next_index.saturating_sub(1);
                    // Realign to a char boundary when we jumped.
                    while index < paragraph.len()
                        && !paragraph.is_char_boundary(index)
                    {
                        index += 1;
                    }
                    index = index.saturating_sub(1);
                }
                _ => {}
            }
        }
        index += char_len;
    }
    if start < paragraph.len() {
        let tail = paragraph[start..].trim().to_string();
        if !tail.is_empty() {
            sentences.push(tail);
        }
    }
    if sentences.is_empty() && !paragraph.trim().is_empty() {
        sentences.push(paragraph.trim().to_string());
    }
    sentences
}

fn is_teaching_sentence(sentence: &str, stem: &str) -> bool {
    let trimmed = sentence.trim();
    let add_prefix = format!("Add one with `Name @{stem}/`");
    if let Some(rest) = trimmed.strip_prefix(&add_prefix) {
        let rest = rest.trim();
        if rest == "." {
            return true;
        }
        if let Some(after_semi) = rest.strip_prefix(';') {
            let after_semi = after_semi.trim();
            for verb in ["and sort", "every record"] {
                let expected = format!("browse {verb} in [[{stem}.base]].");
                if after_semi == expected {
                    return true;
                }
            }
        }
        return false;
    }
    for verb in ["and sort", "every record"] {
        let expected = format!("Browse {verb} in [[{stem}.base]].");
        if trimmed == expected {
            return true;
        }
    }
    false
}

fn album_text_tally_placeholder(_album_text: &str) -> String {
    // The Records region head title embeds the tally; for locating the
    // owned region we only need the heading name, so any title works.
    // `owned_regions` ignores the head title for ownership.
    String::new()
}

/// Load one record edition: resolve the record's album from its parent,
/// build the full album edition, then select the single record.
pub(crate) fn load_record_edition<L: SourceLoader>(
    store: &mut SourceStore<L>,
    bob_dir: &Path,
    record_route: &str,
    snapshot_date: NaiveDate,
    include_legacy_sources: bool,
    show_hidden: bool,
) -> Result<RecordEdition, AlbumEditionError> {
    let record_relative = record_route_to_relative(record_route);
    let (_, record_bytes) = store
        .read_vault_relative(
            &record_relative,
            SourceRead::Content(ContentRole::Member),
        )
        .map_err(|message| {
            AlbumEditionError::new(
                format!("record {record_route} could not be read: {message}"),
                Some("`-M` prints the note as written".to_owned()),
            )
        })?;
    let record_text = String::from_utf8_lossy(&record_bytes).into_owned();
    let parent_stem = record_parent_stem(&record_text).ok_or_else(|| {
        AlbumEditionError::new(
            format!("record {record_route} has no parent album"),
            None,
        )
    })?;
    let edition = load_album_edition(
        store,
        bob_dir,
        &parent_stem,
        snapshot_date,
        include_legacy_sources,
        show_hidden,
    )
    .map_err(|error| {
        // A record whose album does not resolve is not an edition; the
        // caller falls back to an ordinary note. Preserve the refusal text
        // so the fallback is explicit.
        AlbumEditionError::new(
            format!(
                "record {record_route} is not an edition: {}",
                error.message
            ),
            error.hint,
        )
    })?;
    let index = edition
        .members
        .iter()
        .position(|member| {
            member.route == record_route
                || member.stem.eq_ignore_ascii_case(
                    record_route.rsplit('/').next().unwrap_or(record_route),
                )
        })
        .ok_or_else(|| {
            AlbumEditionError::refuse(format!(
                "record {record_route} is not a member of album {parent_stem}"
            ))
        })?;
    Ok(RecordEdition {
        edition,
        record_index: index,
    })
}

fn record_route_to_relative(route: &str) -> PathBuf {
    let trimmed = route.trim().trim_matches(|ch| ch == '[' || ch == ']');
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed).trim();
    let without_alias = without_fragment
        .split('|')
        .next()
        .unwrap_or(without_fragment);
    let mut relative = without_alias.trim().to_owned();
    if !relative.to_ascii_lowercase().ends_with(".md") {
        relative.push_str(".md");
    }
    PathBuf::from(relative)
}

fn record_parent_stem(record_text: &str) -> Option<String> {
    use crate::native::projects::{frontmatter_value, parse_frontmatter};
    let frontmatter = parse_frontmatter(record_text)?;
    let raw = frontmatter_value(&frontmatter, "parent")?;
    let trimmed = raw.trim().trim_matches('"');
    let inner = trimmed
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
        .unwrap_or(trimmed);
    let (target, _) = inner.split_once('|').unwrap_or((inner, ""));
    let base = target.split('/').next_back().unwrap_or(target);
    let base = base.split('#').next().unwrap_or(base).trim();
    if base.is_empty() {
        return None;
    }
    confined_album_route(&base.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::grouping::group_records;
    use crate::native::albums::index::render_callout;
    use crate::native::highlights_ref::note_snapshot::classify::CountingLoader;
    use std::fs;

    const SNAPSHOT_DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 12, 3)
    {
        Some(date) => date,
        None => panic!("snapshot date"),
    };

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new(files: &[(&str, &str)]) -> Self {
            let temp = tempfile::tempdir().expect("temp vault");
            for (relative, contents) in files {
                let path = temp.path().join(relative);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).expect("create parent");
                }
                fs::write(&path, contents).expect("write fixture");
            }
            let root = temp.path().canonicalize().expect("canonical root");
            Self { _temp: temp, root }
        }

        fn counting_store(&self) -> SourceStore<CountingLoader> {
            let mut preloaded = Vec::new();
            collect_files(&self.root, &mut preloaded);
            let files = preloaded
                .iter()
                .map(|path| {
                    (path.clone(), fs::read(path).expect("read fixture"))
                })
                .collect();
            SourceStore::with_loader(
                &self.root,
                CountingLoader::with_files(files),
            )
            .expect("open store")
        }

        fn counting_store_without(
            &self,
            skip: &[&str],
        ) -> SourceStore<CountingLoader> {
            let mut preloaded = Vec::new();
            collect_files(&self.root, &mut preloaded);
            let files = preloaded
                .iter()
                .filter(|path| {
                    let relative = path
                        .strip_prefix(&self.root)
                        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default();
                    !skip.iter().any(|wanted| relative == *wanted)
                })
                .map(|path| {
                    (path.clone(), fs::read(path).expect("read fixture"))
                })
                .collect();
            SourceStore::with_loader(
                &self.root,
                CountingLoader::with_files(files),
            )
            .expect("open store")
        }
    }

    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            if entry.file_type().expect("type").is_dir() {
                collect_files(&path, out);
            } else {
                out.push(path.canonicalize().expect("canonical file"));
            }
        }
    }

    fn area_note() -> (&'static str, &'static str) {
        ("area.md", "---\ntype: [[area]]\n---\n# Area\n")
    }

    fn album_note(stem: &str, plural: &str, fields: &str) -> String {
        format!(
            "---\ntype: [[album]]\nparent: \"[[area]]\"\nsummary: {stem} collection\nrecord:\n  noun: place\n  label: Place\n  plural: {plural}\n  fields:\n{fields}---\n# {stem}\nTrack {plural} with `Name @{stem}/`; browse every record in [[{stem}.base]].\n"
        )
    }

    fn status_fields() -> &'static str {
        "    status:\n      required: true\n      values:\n        to_try: \"\\U0001F516 To try\"\n        liked: \"\\U0001F49A Liked\"\n"
    }

    fn member(
        title: &str,
        status: Option<&str>,
        extra: &str,
        body: &str,
    ) -> String {
        let mut front = format!("---\ntitle: {title}\nparent: \"[[eat]]\"\n");
        if let Some(status) = status {
            front.push_str(&format!("status: {status}\n"));
        }
        front.push_str(extra);
        front.push_str("---\n");
        format!("{front}{body}")
    }

    fn basic_fixture() -> Fixture {
        let album = album_note("eat", "restaurants", status_fields());
        Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            (
                "eat/a.md",
                &member(
                    "A place",
                    Some("to_try"),
                    "claim: Short\n",
                    "Body text.\n",
                ),
            ),
            (
                "eat/b.md",
                &member(
                    "B place",
                    Some("liked"),
                    "claim: Short\n",
                    "More body.\n",
                ),
            ),
        ])
    }

    #[test]
    fn single_read_counts_album_plus_members() {
        let fixture = basic_fixture();
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_eq!(edition.members.len(), 2);
        assert_eq!(
            store.loader().reads(),
            4,
            "1 album plus 2 members plus 1 parent for the kicker title"
        );
    }

    #[test]
    fn stale_callout_member_still_appears() {
        let album = album_note("eat", "restaurants", status_fields());
        let stale = format!(
            "{album}\n## Records\n> [!records] 1 restaurant\n> - [[eat/a|A place]]\n"
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &stale),
            (
                "eat/a.md",
                &member("A place", Some("to_try"), "claim: Short\n", "Body.\n"),
            ),
            (
                "eat/b.md",
                &member("B place", Some("liked"), "claim: Short\n", "Body.\n"),
            ),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_eq!(edition.members.len(), 2);
        assert!(
            edition.members.iter().any(|item| item.stem == "b"),
            "folder member missing from the stored callout still prints"
        );
    }

    #[test]
    fn every_member_appears_exactly_once() {
        let fixture = basic_fixture();
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let mut routes: Vec<&str> = edition
            .members
            .iter()
            .map(|item| item.route.as_str())
            .collect();
        routes.sort_unstable();
        routes.dedup();
        assert_eq!(routes.len(), edition.members.len());
        assert_eq!(edition.counters.records, 2);
        let total: usize = edition.counters.full
            + edition.counters.row
            + edition.counters.bare;
        assert_eq!(total, 2);
    }

    #[test]
    fn edition_order_matches_index_callout_order() {
        let album = album_note("eat", "restaurants", status_fields());
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            (
                "eat/zebra.md",
                &member("Zebra", Some("to_try"), "", "Body.\n"),
            ),
            (
                "eat/apple.md",
                &member("Apple", Some("to_try"), "", "Body.\n"),
            ),
            (
                "eat/mango.md",
                &member("Mango", Some("liked"), "", "Body.\n"),
            ),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let stems: Vec<&str> = edition
            .members
            .iter()
            .map(|item| item.stem.as_str())
            .collect();
        // Declared choice order (to_try before liked), then title order.
        assert_eq!(stems, vec!["apple", "zebra", "mango"]);
        // Single-semantic-authority: same order as render_callout rows.
        let indexed: Vec<IndexedRecord> = ["apple", "zebra", "mango"]
            .iter()
            .map(|stem| {
                let relative = PathBuf::from(format!("eat/{stem}.md"));
                let (_, bytes) = store
                    .read_vault_relative(&relative, SourceRead::Lookup)
                    .expect("read member");
                let text = String::from_utf8_lossy(&bytes).into_owned();
                staged_record(relative, (*stem).to_owned(), &text)
            })
            .collect();
        let grouping_records = indexed
            .iter()
            .map(GroupingRecord::from_indexed)
            .collect::<Vec<_>>();
        let record_type = edition_record_type(&fixture, &mut store);
        let grouping = group_records(
            &record_type.fields,
            None,
            None,
            &[],
            &grouping_records,
        );
        let nouns = RecordNouns {
            singular: "restaurant",
            plural: "restaurants",
        };
        let callout = render_callout(
            "eat",
            &nouns,
            &record_type.fields,
            &grouping,
            None,
            3,
        );
        let callout_order: Vec<String> = callout
            .iter()
            .filter_map(|line| {
                line.split("[[eat/").nth(1).map(|rest| {
                    rest.split(['|', ']']).next().unwrap_or("").to_owned()
                })
            })
            .collect();
        assert_eq!(callout_order, vec!["apple", "zebra", "mango"]);
        assert_eq!(stems, callout_order);
    }

    fn edition_record_type(
        _fixture: &Fixture,
        store: &mut SourceStore<CountingLoader>,
    ) -> RecordType {
        let (_, bytes) = store
            .read_vault_relative(Path::new("eat.md"), SourceRead::Lookup)
            .expect("read album");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let declaration = parse_album_declaration(Path::new("eat.md"), &text)
            .expect("parse album");
        declaration.record_type.expect("record type")
    }

    #[test]
    fn index_by_subgroups_appear_above_twelve_members() {
        // index_by: visited with a real album note.
        let album_with_index = "---\ntype: [[album]]\nparent: \"[[area]]\"\nsummary: eat collection\nindex_by: visited\nrecord:\n  noun: place\n  label: Place\n  plural: restaurants\n  fields:\n    status:\n      required: true\n      values:\n        to_try: \"To try\"\n        liked: \"Liked\"\n    visited: {}\n---\n# eat\n";
        let mut files: Vec<(String, String)> = vec![
            (area_note().0.to_owned(), area_note().1.to_owned()),
            ("eat.md".to_owned(), album_with_index.to_owned()),
        ];
        for index in 0..13 {
            let stem = format!("r{index:02}");
            let visited = if index < 7 { "downtown" } else { "uptown" };
            files.push((
                format!("eat/{stem}.md"),
                member(
                    &format!("Place {index:02}"),
                    Some("to_try"),
                    &format!("visited: {visited}\n"),
                    "Body.\n",
                ),
            ));
        }
        // One member without a visited value exercises No <field>.
        files.push((
            "eat/r13.md".to_owned(),
            member("Place 13", Some("to_try"), "", "Body.\n"),
        ));
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, contents)| (path.as_str(), contents.as_str()))
            .collect();
        let fixture = Fixture::new(&refs);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let subgrouped =
            edition.members.iter().any(|item| item.subgroup.is_some());
        assert!(subgrouped, "large groups use index_by subgroups");
        assert!(
            edition
                .members
                .iter()
                .any(|item| item.subgroup.as_deref() == Some("No Visited")),
            "missing subgroup value prints as No <field label>"
        );
    }

    #[test]
    fn featured_rule_needs_long_plain_text() {
        // Short text is not featured; suggest and list text are not featured.
        let fields = "    status:\n      required: true\n      values:\n        to_try: \"To try\"\n        liked: \"Liked\"\n    claim: {}\n    tagline: {suggest: true}\n    notes: {list: true}\n";
        let long_claim = "x".repeat(90);
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album_note("eat", "restaurants", fields)),
            (
                "eat/a.md",
                &member(
                    "A",
                    Some("to_try"),
                    &format!("claim: {long_claim}\ntagline: {long_claim}\nnotes: [{long_claim}]\n"),
                    "",
                ),
            ),
            (
                "eat/b.md",
                &member("B", Some("liked"), "claim: short\n", ""),
            ),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let a = edition
            .members
            .iter()
            .find(|item| item.stem == "a")
            .expect("member a");
        assert!(
            a.fields.iter().any(|field| {
                field.key == "claim"
                    && matches!(field.display, FieldDisplay::Featured { .. })
            }),
            "long plain text is featured"
        );
        assert!(
            !a.fields.iter().any(|field| {
                field.key == "tagline"
                    && matches!(field.display, FieldDisplay::Featured { .. })
            }),
            "suggest text is never featured"
        );
        assert!(
            !a.fields.iter().any(|field| {
                field.key == "notes"
                    && matches!(field.display, FieldDisplay::Featured { .. })
            }),
            "list text is never featured"
        );
        // Short text is not featured: an album whose longest value is short
        // has no featured field at all.
        let short_fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album_note("eat", "restaurants", fields)),
            (
                "eat/a.md",
                &member("A", Some("to_try"), "claim: short\n", ""),
            ),
            ("eat/b.md", &member("B", Some("liked"), "claim: tiny\n", "")),
        ]);
        let mut short_store = short_fixture.counting_store();
        let short_edition = load_album_edition(
            &mut short_store,
            &short_fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load short edition");
        assert!(
            !short_edition.members.iter().any(|item| {
                item.fields.iter().any(|field| {
                    matches!(field.display, FieldDisplay::Featured { .. })
                })
            }),
            "short text is not featured"
        );
    }

    #[test]
    fn placeholder_stub_renders_for_dots() {
        let fields = "    status:\n      required: true\n      values:\n        to_try: \"To try\"\n        liked: \"Liked\"\n    claim: {}\n";
        let long_claim = "y".repeat(90);
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album_note("eat", "restaurants", fields)),
            (
                "eat/a.md",
                &member(
                    "A",
                    Some("to_try"),
                    &format!("claim: {long_claim}\n"),
                    "",
                ),
            ),
            ("eat/b.md", &member("B", Some("liked"), "claim: ...\n", "")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let b = edition
            .members
            .iter()
            .find(|item| item.stem == "b")
            .expect("member b");
        assert!(
            b.fields.iter().any(|field| {
                field.key == "claim"
                    && matches!(field.display, FieldDisplay::FeaturedStub)
            }),
            "... produces a stub"
        );
    }

    #[test]
    fn walk_line_and_source_dump_are_removed_and_counted() {
        let fields = status_fields();
        let album = album_note("eat", "restaurants", fields);
        let walk = "[[eat|↑ Eat]]";
        let dump = "## Source\n\n```\nlegacy dump\n```\n";
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            (
                "eat/a.md",
                &member(
                    "A",
                    Some("to_try"),
                    "",
                    &format!("{walk}\nReal body.\n\n{dump}"),
                ),
            ),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let member_a = &edition.members[0];
        assert!(!member_a.body_text.contains("↑ Eat"));
        assert!(!member_a.body_text.contains("legacy dump"));
        assert!(member_a.body_text.contains("Real body."));
        assert_eq!(edition.counters.walk_lines_removed, 1);
        assert_eq!(edition.counters.legacy_sources_omitted, 1);

        // -C keeps the dump.
        let mut store = fixture.counting_store();
        let kept = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            true,
            false,
        )
        .expect("load with -C");
        assert!(kept.members[0].body_text.contains("legacy dump"));

        // A Source section with prose stays.
        let prose_dump = "## Source\n\n```\nlegacy\n```\n\nKept prose.\n";
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", prose_dump)),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(edition.members[0].body_text.contains("Kept prose."));
        assert_eq!(edition.counters.legacy_sources_omitted, 0);
    }

    #[test]
    fn intro_removes_legacy_chrome_movies_shape() {
        let fields = status_fields();
        let mut album = album_note("movies", "movies", fields);
        album.push_str(
            "\nMovies to watch and what we thought of them, with one record per movie. Add one with `Name @movies/`; browse and sort in [[movies.base]].\n\nSchema: `bob records show place`\n\n## Records\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("movies.md", &album),
            ("movies/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "movies",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition.intro_text.contains(
                "Movies to watch and what we thought of them, with one record per movie."
            ),
            "authored prose stays: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Add one with"),
            "teaching sentence removed: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Schema:"),
            "schema line removed: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("## Records"),
            "empty Records heading removed: {:?}",
            edition.intro_text
        );
        assert!(
            edition.counters.walk_lines_removed >= 3,
            "chrome counted: {}",
            edition.counters.walk_lines_removed
        );
    }

    #[test]
    fn intro_removes_legacy_chrome_eat_shape_and_keeps_prose() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album.push_str(
            "\nRestaurants [[kelly|Kelly]] and I have tried. Each record keeps its verdict. Add one with `Name @eat/`.\n\nCategories run morning to night, which is also the `]n` walk order.\n\nBrowse and sort in [[eat.base]]. Related: [[drink]] · [[maybe_eat]].\n\nSchema: `bob records show place` \n\n## Records\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition
                .intro_text
                .contains("Categories run morning to night"),
            "authored paragraph stays: {:?}",
            edition.intro_text
        );
        assert!(
            edition.intro_text.contains("Related:"),
            "authored Related stays: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Add one with"),
            "teaching sentence removed: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Browse and sort"),
            "browse sentence removed: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Schema:"),
            "schema line removed: {:?}",
            edition.intro_text
        );
    }

    #[test]
    fn intro_keeps_near_miss_sentence() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album.push_str(
            "\nAdd one with `Name @other/`; browse and sort in [[other.base]].\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition.intro_text.contains("Add one with `Name @other/`"),
            "near-miss for another stem stays: {:?}",
            edition.intro_text
        );
    }

    #[test]
    fn intro_keeps_list_items_separate_and_drops_bulleted_chrome() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        let chrome = render_intro("restaurants", "eat");
        album.push_str(&format!(
            "\n- {}\n- An authored list item stays separate.\n  Its continuation stays indented.\n",
            chrome.trim()
        ));
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition
                .intro_text
                .lines()
                .any(|line| line == "- An authored list item stays separate."),
            "authored list item keeps its own marker and line: {:?}",
            edition.intro_text
        );
        assert!(
            edition
                .intro_text
                .lines()
                .any(|line| line == "  Its continuation stays indented."),
            "list continuation keeps its indentation: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Track restaurants"),
            "bulleted generated chrome is dropped: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("\\-"),
            "list items are not flattened into escaped markers: {:?}",
            edition.intro_text
        );
    }

    #[test]
    fn intro_keeps_callout_lines_with_their_blockquote_prefixes() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album.push_str("\n> [!note] Intro callout\n> An authored body line.\n");
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition
                .intro_text
                .lines()
                .any(|line| line == "> [!note] Intro callout"),
            "callout title keeps its prefix: {:?}",
            edition.intro_text
        );
        assert!(
            edition
                .intro_text
                .lines()
                .any(|line| line == "> An authored body line."),
            "blockquote body keeps its prefix: {:?}",
            edition.intro_text
        );
    }

    #[test]
    fn intro_keeps_table_rows_separate() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album.push_str(
            "\n| Column | Value |\n| --- | --- |\n| Record | Authored value |\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        for row in [
            "| Column | Value |",
            "| --- | --- |",
            "| Record | Authored value |",
        ] {
            assert!(
                edition.intro_text.lines().any(|line| line == row),
                "table row remains a separate block line: {:?}",
                edition.intro_text
            );
        }
    }

    #[test]
    fn intro_strips_teaching_sentence_inside_a_list_item() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album.push_str(
            "\n- Browse every record in [[eat.base]]. Authored detail stays.\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert!(
            edition
                .intro_text
                .lines()
                .any(|line| line == "- Authored detail stays."),
            "authored text keeps the list marker: {:?}",
            edition.intro_text
        );
        assert!(
            !edition.intro_text.contains("Browse every record"),
            "teaching sentence is removed: {:?}",
            edition.intro_text
        );
    }

    #[test]
    fn parent_project_without_title_yields_humanized_kicker() {
        let fields = status_fields();
        let mut album = album_note("eat", "restaurants", fields);
        album = album.replace("[[area]]", "[[sase_blog]]");
        let fixture = Fixture::new(&[
            ("sase_blog.md", "---\ntype: [[project]]\n---\n"),
            ("area.md", "---\ntype: [[area]]\n---\n# Area\n"),
            ("eat.md", &album),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let title =
            crate::native::ref_library::migrate_zorg::titleize_id("sase_blog");
        assert_eq!(title, "SASE Blog");
        assert_eq!(title.to_uppercase(), "SASE BLOG");
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_eq!(
            edition.parent_crumb, "SASE Blog",
            "parent project with no title yields humanized kicker: {:?}",
            edition.parent_crumb
        );
    }

    #[test]
    fn invalid_yaml_record_is_kept_and_flagged() {
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album_note("eat", "restaurants", status_fields())),
            (
                "eat/good.md",
                &member("Good", Some("to_try"), "", "Body.\n"),
            ),
            (
                "eat/bad.md",
                "---\ntitle: [unclosed\nstatus: to_try\n---\nBody.\n",
            ),
        ]);
        let mut store = fixture.counting_store();
        let edition = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_eq!(edition.members.len(), 2);
        assert_eq!(edition.counters.invalid_frontmatter, 1);
        let bad = edition
            .members
            .iter()
            .find(|item| item.stem == "bad")
            .expect("bad member kept");
        assert!(bad.invalid_frontmatter);
        assert!(!bad.title.trim().is_empty());
    }

    #[test]
    fn unreadable_member_refuses_after_relist() {
        let fixture = basic_fixture();
        let mut store = fixture.counting_store_without(&["eat/b.md"]);
        let error = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect_err("unreadable member refuses");
        assert!(error.message.contains("could not be read"));
    }

    #[test]
    fn invalid_schema_refuses() {
        let bad_album = "---\ntype: [[album]]\nparent: \"[[area]]\"\nsummary: eat collection\nrecord:\n  noun: restaurant\n  fields:\n    title: {}\n---\n# eat\n";
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", bad_album),
            ("eat/a.md", &member("A", None, "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let error = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect_err("invalid schema refuses");
        assert!(
            error.message.to_ascii_lowercase().contains("invalid"),
            "unexpected refusal: {}",
            error.message
        );
    }

    #[test]
    fn damaged_records_region_refuses() {
        let album = album_note("eat", "restaurants", status_fields());
        let damaged = format!(
            "{album}\n## Records\n> [!records] one\n> - [[eat/a|A]]\n\n## Records\n> [!records] two\n> - [[eat/a|A]]\n"
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &damaged),
            ("eat/a.md", &member("A", Some("to_try"), "", "Body.\n")),
        ]);
        let mut store = fixture.counting_store();
        let error = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect_err("damaged region refuses");
        assert!(error.message.contains("damaged Records region"));
    }

    #[test]
    fn digest_is_stable_and_changes_with_members() {
        let fixture = basic_fixture();
        let mut first_store = fixture.counting_store();
        let first = load_album_edition(
            &mut first_store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        let mut second_store = fixture.counting_store();
        let second = load_album_edition(
            &mut second_store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_eq!(first.digest, second.digest);
        assert_eq!(first.digest.len(), 64);

        let changed_album = album_note("eat", "restaurants", status_fields());
        let changed = Fixture::new(&[
            area_note(),
            ("eat.md", &changed_album),
            (
                "eat/a.md",
                &member(
                    "A place",
                    Some("to_try"),
                    "claim: Short\n",
                    "Changed body.\n",
                ),
            ),
            (
                "eat/b.md",
                &member(
                    "B place",
                    Some("liked"),
                    "claim: Short\n",
                    "More body.\n",
                ),
            ),
        ]);
        let mut changed_store = changed.counting_store();
        let third = load_album_edition(
            &mut changed_store,
            &changed.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load edition");
        assert_ne!(first.digest, third.digest);
    }

    #[test]
    fn omitted_views_split_restorable_from_bookkeeping() {
        assert_eq!(edition_masthead_omitted(0, 0), None);
        assert_eq!(
            edition_masthead_omitted(0, 1),
            Some("1 legacy Source sections (-C restores)".to_string()),
        );
        assert_eq!(
            edition_masthead_omitted(1, 1),
            Some(
                "1 hidden note (-U restores) · 1 legacy Source sections (-C restores)"
                    .to_string()
            ),
        );
        assert_eq!(
            edition_dry_run_omitted(0, 2, 0, 0),
            Some("2 legacy Source sections (-C restores)".to_string()),
        );
        assert_eq!(
            edition_dry_run_omitted(3, 1, 15, 2),
            Some(
                "3 hidden notes (-U restores) · 1 legacy Source sections (-C restores) · 15 hidden keys · 2 walk lines removed"
                    .to_string()
            ),
        );
        assert_eq!(edition_dry_run_omitted(0, 0, 0, 0), None);
        assert_eq!(
            edition_dry_run_omitted(0, 0, 3, 0),
            Some("3 hidden keys".to_string()),
        );
    }

    #[test]
    fn hiding_strips_tagged_notes_and_show_hidden_keeps_them() {
        let album = album_note("eat", "restaurants", status_fields());
        let hidden_body = concat!(
            "[[eat|↑ Eat]]\n\n## Notes\n\n",
            "- keep me\n",
            "- Rec parent #hide\n",
            "  - Why: because\n",
            "  - Where: here\n",
            "  - Fix: do it\n",
        );
        let fixture = Fixture::new(&[
            area_note(),
            ("eat.md", &album),
            (
                "eat/a.md",
                &member(
                    "A place",
                    Some("to_try"),
                    "claim: Short\n",
                    hidden_body,
                ),
            ),
            (
                "eat/b.md",
                &member(
                    "B place",
                    Some("liked"),
                    "claim: Short\n",
                    "More body.\n",
                ),
            ),
        ]);
        let mut store = fixture.counting_store();
        let hidden = load_album_edition(
            &mut store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load hidden edition");
        let a = hidden
            .members
            .iter()
            .find(|member| member.stem == "a")
            .expect("member a");
        assert_eq!(a.hidden_notes, 1);
        assert!(
            a.body_text.contains("keep me"),
            "visible notes stay, got:\n{}",
            a.body_text
        );
        assert!(
            !a.body_text.contains("Rec parent")
                && !a.body_text.contains("Why:"),
            "hidden subtree drops, got:\n{}",
            a.body_text
        );

        let mut shown_store = fixture.counting_store();
        let shown = load_album_edition(
            &mut shown_store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            true,
        )
        .expect("load shown edition");
        let a_shown = shown
            .members
            .iter()
            .find(|member| member.stem == "a")
            .expect("member a");
        assert_eq!(a_shown.hidden_notes, 1);
        assert!(
            a_shown.body_text.contains("Rec parent")
                && a_shown.body_text.contains("Why:"),
            "-U keeps the source body, got:\n{}",
            a_shown.body_text
        );
        let b = shown
            .members
            .iter()
            .find(|member| member.stem == "b")
            .expect("member b");
        assert_eq!(b.hidden_notes, 0);
        assert_eq!(
            b.body_text,
            hidden
                .members
                .iter()
                .find(|member| member.stem == "b")
                .expect("hidden b")
                .body_text
        );
    }

    #[test]
    fn record_edition_matches_its_album_card() {
        let fixture = basic_fixture();
        let mut store = fixture.counting_store();
        let record = load_record_edition(
            &mut store,
            &fixture.root,
            "eat/a",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load record edition");
        let mut album_store = fixture.counting_store();
        let album = load_album_edition(
            &mut album_store,
            &fixture.root,
            "eat",
            SNAPSHOT_DATE,
            false,
            false,
        )
        .expect("load album");
        let from_album = album
            .members
            .iter()
            .find(|item| item.stem == "a")
            .expect("album card");
        assert_eq!(record.record().title, from_album.title);
        assert_eq!(record.record().body_text, from_album.body_text);
        assert_eq!(record.record().fields, from_album.fields);
    }
}
