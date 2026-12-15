//! Convert the engine-neutral album model into the note-snapshot view and
//! projected-Markdown contract.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use chrono::NaiveDate;

use super::{
    album::{
        edition_masthead_omitted, hidden_notes_phrase, load_album_edition,
        load_record_edition, AlbumCounters, AlbumDensity, AlbumEdition,
        AlbumEditionGroup, AlbumField, AlbumMember, EmptyGroup, FieldDisplay,
    },
    classify::{
        source_identity, ClassifiedNote, ContentRole, NoteKind, SourceLoader,
        SourceRead, SourceStore,
    },
    obsidian::SnapshotSettings,
    resolve::{obsidian_uri, AttachmentIndex},
    transclusion::{
        project_edition_body, EditionBodyProjection, SnapshotProjection,
    },
    view::{
        AnchorIdentity, AnchorKind, Block, Chip, ChipKind, EditionField,
        EditionGroup, EditionKind, EditionRecord, EditionSource, EditionView,
        Inline, KeyField, KeyRow, LinkTarget as ViewLinkTarget, SnapshotAnchor,
        SnapshotAsset, SnapshotMasthead, SnapshotSummary, SnapshotView,
        SnapshotWarning, SourceIdentity,
    },
};
use crate::native::{
    albums::{
        prose_story::{Place, Story},
        tracks::{
            chapter_children, effective_track_fields, track_alias,
            track_ancestors, track_choice_description,
            track_key_is_effectively_safe, track_path, track_tally_head,
            TrackMembership,
        },
    },
    markdown::section_number::SectionCounter,
};

use super::plan::SnapshotTitleSource;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AlbumEditionSummary {
    pub kind: EditionKind,
    pub counters: AlbumCounters,
    pub record_anchor_ids: Vec<String>,
    pub plural: String,
    pub group_plural: Option<String>,
    pub shown_members: usize,
    pub total_members: usize,
    pub track_tally: Option<String>,
    pub track_sections: usize,
    pub track_full: usize,
    pub track_rows: usize,
    pub track_bare: usize,
    /// Tagged `#hide` roots across printed records, including under `-U`.
    pub hidden_notes: usize,
    pub show_hidden: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct AlbumProjectionPlan {
    pub projection: SnapshotProjection,
    pub display_title: String,
    pub identity_title: String,
    pub title_source: SnapshotTitleSource,
    pub consumed_title_heading: Option<String>,
    pub source_digest: String,
    pub source_kind: &'static str,
    pub album: AlbumEditionSummary,
    pub dated_stem: String,
}

/// Distinguishes a track whose edition cannot be built from every other
/// projection failure, so `-M` can fall through without matching message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AlbumProjectionError {
    TrackUnavailable(String),
    Other(String),
}

impl AlbumProjectionError {
    fn track_unavailable(reason: impl Into<String>) -> Self {
        Self::TrackUnavailable(reason.into())
    }
}

impl From<String> for AlbumProjectionError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl std::fmt::Display for AlbumProjectionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TrackUnavailable(reason) => write!(
                formatter,
                "track edition unavailable: {reason}; run `bob albums check` (or pass -M to print the stored page as written)"
            ),
            Self::Other(message) => write!(formatter, "{message}"),
        }
    }
}

#[derive(Clone, Debug)]
struct TrackEditionTarget {
    album_route: String,
    field: String,
    value: String,
}

#[derive(Clone, Debug)]
struct TrackEditionScope {
    field: String,
    field_label: String,
    value: String,
    label: String,
    alias: String,
    ancestor_labels: Vec<String>,
    description: Option<String>,
    tally: String,
    groups: Vec<AlbumEditionGroup>,
    member_routes: Vec<String>,
    empty_groups: Vec<EmptyGroup>,
    total_members: usize,
    direct_members: Vec<String>,
    numbered: bool,
    section_numbers: TrackSectionNumbers,
}

/// Number depth of the last stored heading level, H6; deeper titles are bold
/// text without a number.
const MAX_NUMBERED_DEPTH: usize = 5;

#[derive(Clone, Debug, Default)]
struct TrackSectionNumbers {
    records: HashMap<String, String>,
    groups: HashMap<String, String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project_album_snapshot<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    settings: &SnapshotSettings,
    snapshot_date: NaiveDate,
    title_override: Option<&str>,
    include_legacy_sources: bool,
    show_hidden: bool,
    section_names: &[String],
    syntax: &super::obsidian::SyntaxProjection,
    selected_title: (String, SnapshotTitleSource, Option<String>),
) -> Result<Option<AlbumProjectionPlan>, AlbumProjectionError> {
    let bob_dir = store.vault_root().to_path_buf();
    let track_target = if note.kind == NoteKind::Track {
        Some(read_track_target(store, note, &syntax.parsed.raw_bytes)?)
    } else {
        None
    };
    let (kind, edition, selected_member) = match note.kind {
        NoteKind::Album => (
            EditionKind::Album,
            load_album_edition(
                store,
                &bob_dir,
                &note.identity.route,
                snapshot_date,
                include_legacy_sources,
                show_hidden,
            )
            .map_err(|error| AlbumProjectionError::Other(error.to_string()))?,
            None,
        ),
        NoteKind::Record => {
            let Ok(record_edition) = load_record_edition(
                store,
                &bob_dir,
                &note.identity.route,
                snapshot_date,
                include_legacy_sources,
                show_hidden,
            ) else {
                // A typed record without a resolvable parent album keeps the
                // ordinary-note route.
                return Ok(None);
            };
            let selected = record_edition.record_index;
            (EditionKind::Record, record_edition.edition, Some(selected))
        }
        NoteKind::Track => {
            let target = track_target
                .as_ref()
                .expect("track targets are read before edition routing");
            (
                EditionKind::Track,
                load_album_edition(
                    store,
                    &bob_dir,
                    &target.album_route,
                    snapshot_date,
                    include_legacy_sources,
                    show_hidden,
                )
                .map_err(|error| {
                    AlbumProjectionError::Other(error.to_string())
                })?,
                None,
            )
        }
        _ => return Ok(None),
    };

    let track_scope = track_target
        .as_ref()
        .map(|target| resolve_track_scope(note, &edition, target))
        .transpose()?;
    let original_member_count = track_scope
        .as_ref()
        .map_or(edition.members.len(), |scope| scope.total_members);
    let mut selected_indices: Vec<usize> = match (selected_member, &track_scope)
    {
        (None, Some(scope)) => {
            member_indices_for_routes(&edition, &scope.member_routes)
        }
        (Some(index), _) => vec![index],
        (None, None) => (0..edition.members.len()).collect(),
    };
    if kind == EditionKind::Record && !section_names.is_empty() {
        return Err(
            "a record edition has no groups; -S selects album groups only"
                .to_string()
                .into(),
        );
    }
    if kind == EditionKind::Track && !section_names.is_empty() {
        let scope = track_scope.as_ref().expect("track scope is resolved");
        if scope.groups.is_empty() {
            return Err(
                "a leaf track has no sections; -S selects a parent track's subtracks"
                    .to_string()
                    .into(),
            );
        }
        let requested = section_names
            .iter()
            .map(|name| normalize_group_key(name))
            .collect::<HashSet<_>>();
        if requested.contains("") {
            return Err("section names cannot be empty".to_string().into());
        }
        let mut selected_values = HashSet::new();
        collect_selected_group_values(
            &scope.groups,
            &requested,
            false,
            &mut selected_values,
        );
        let mut routes = Vec::new();
        for membership in &edition.track_model.memberships {
            if membership.field == scope.field
                && selected_values.contains(&membership.value)
            {
                routes.extend(
                    membership
                        .direct_members
                        .iter()
                        .map(|member| member.path.clone()),
                );
            }
        }
        selected_indices = member_indices_for_routes(&edition, &routes);
        if selected_indices.is_empty() {
            return Err(format!(
                "none of the requested track sections exist: {}; available groups: {}",
                section_names.join(", "),
                outline_group_labels(&scope.groups).join(" · ")
            )
            .into());
        }
    }
    if kind == EditionKind::Album && !section_names.is_empty() {
        let requested = section_names
            .iter()
            .map(|name| normalize_group_key(name))
            .collect::<HashSet<_>>();
        if requested.contains("") {
            return Err("section names cannot be empty".to_string().into());
        }
        let mut selected_values = HashSet::new();
        collect_selected_group_values(
            &edition.groups,
            &requested,
            false,
            &mut selected_values,
        );
        let matched = edition
            .members
            .iter()
            .enumerate()
            .filter(|(_, member)| {
                member_in_selected_groups(member, &selected_values)
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if matched.is_empty() {
            let available = outline_group_labels(&edition.groups);
            return Err(format!(
                "none of the requested album groups exist: {}; available groups: {}",
                section_names.join(", "),
                if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(" · ")
                }
            )
            .into());
        }
        selected_indices = matched;
    }

    let (selected_root_title, title_source, consumed_title_heading) =
        selected_title;
    let display_title =
        if let Some(title) = title_override.filter(|title| !title.is_empty()) {
            title.to_string()
        } else if kind == EditionKind::Record {
            edition
                .members
                .get(selected_member.unwrap_or_default())
                .map(|member| member.title.clone())
                .unwrap_or(selected_root_title)
        } else if let Some(scope) = &track_scope {
            scope.label.clone()
        } else {
            selected_root_title
        };
    let identity_title =
        if title_override.is_some_and(|title| !title.is_empty()) {
            display_title.clone()
        } else if let Some(scope) = &track_scope {
            format!("{} · {}", scope.alias, snapshot_date.format("%Y-%m-%d"))
        } else {
            format!("{} · {}", display_title, snapshot_date.format("%Y-%m-%d"))
        };
    let date_label = snapshot_date.format("%b %-d, %Y").to_string();

    let mut attachments =
        AttachmentIndex::new(store.vault_root().to_path_buf());
    let mut summary = SnapshotSummary::default();
    let mut warnings: Vec<SnapshotWarning> = Vec::new();
    let mut assets = Vec::new();
    let mut intro = Vec::new();
    if kind == EditionKind::Album && !edition.intro_text.trim().is_empty() {
        let projected = project_edition_body(
            store,
            &mut attachments,
            &note.identity,
            &syntax.parsed.raw_bytes,
            &edition.intro_text,
            settings,
        )?;
        intro = projected.blocks.clone();
        if let Some(consumed) = &consumed_title_heading {
            intro.retain(|block| {
                !matches!(block, Block::Heading(heading) if heading.anchor.id == *consumed)
            });
        }
        merge_projection_result(
            &mut summary,
            &mut assets,
            &mut warnings,
            projected,
        );
    }

    let mut projected_records: Vec<EditionRecord> = Vec::new();
    let mut pending_arrows: Vec<Option<String>> = Vec::new();
    let mut used_record_ids = HashSet::new();
    for index in &selected_indices {
        let member = edition.members.get(*index).ok_or_else(|| {
            format!("album edition member index {index} is invalid")
        })?;
        let (canonical, bytes) = store
            .read_vault_relative(
                &member.relative_path,
                SourceRead::Content(ContentRole::Member),
            )
            .map_err(|error| {
                format!("record {} could not be read: {error}", member.route)
            })?;
        let member_identity = source_identity(store.vault_root(), &canonical)
            .ok_or_else(|| {
            format!("record {} is outside the vault", member.route)
        })?;
        let projected = project_edition_body(
            store,
            &mut attachments,
            &member_identity,
            &bytes,
            &member.body_text,
            settings,
        )?;
        let mut body = projected.blocks.clone();
        if edition.dated_notes {
            apply_dated_note_leads(&mut body, snapshot_date);
        }
        let mut used_micro_ids = HashSet::new();
        namespace_body_headings(&mut body, &member.stem, &mut used_micro_ids);
        merge_projection_result(
            &mut summary,
            &mut assets,
            &mut warnings,
            projected,
        );
        let anchor =
            record_anchor(&member_identity, &member.stem, &mut used_record_ids);
        let vault_name = store.vault_name().to_string();
        let record_uri = obsidian_uri(
            &vault_name,
            &member.relative_path.to_string_lossy().replace('\\', "/"),
        );
        // Keep the source arrow out of the same-album rewrite: render the
        // field meta first, rewrite only the field meta, then append the
        // arrow. The arrow therefore never becomes a self-link.
        let card_fields =
            member_fields_for_edition(member, kind, track_scope.as_ref());
        let density =
            member_density_for_edition(member, kind, track_scope.as_ref());
        let (mut meta, fields) = render_fields(
            store,
            &mut attachments,
            &member_identity,
            &bytes,
            &card_fields,
            &vault_name,
            settings,
            &mut summary,
            &mut assets,
            &mut warnings,
        )?;
        if member.hidden_notes > 0 && !show_hidden {
            push_separator(&mut meta);
            meta.push(Inline::Text(hidden_notes_phrase(member.hidden_notes)));
        }
        pending_arrows.push(
            matches!(kind, EditionKind::Album | EditionKind::Track)
                .then_some(record_uri),
        );
        projected_records.push(EditionRecord {
            route: member.route.clone(),
            title: member.title.clone(),
            section_number: track_scope.as_ref().and_then(|scope| {
                scope
                    .section_numbers
                    .records
                    .get(&member.route.to_lowercase())
                    .cloned()
            }),
            anchor,
            row: density != AlbumDensity::Full,
            subgroup: member.subgroup.clone(),
            meta,
            fields,
            body,
        });
    }

    // All card anchors are known before links are rewritten, so filtered
    // members naturally retain their Obsidian link instead of dangling.
    let record_anchors =
        if matches!(kind, EditionKind::Album | EditionKind::Track) {
            projected_records
                .iter()
                .map(|record| {
                    (record.route.to_lowercase(), record.anchor.clone())
                })
                .collect::<HashMap<_, _>>()
        } else {
            HashMap::new()
        };
    let mut heading_anchors = HashMap::new();
    for record in &projected_records {
        collect_body_heading_anchors(&record.body, &mut heading_anchors);
    }
    for (record, pending) in projected_records.iter_mut().zip(pending_arrows) {
        rewrite_blocks(&mut record.body, &record_anchors, &heading_anchors);
        rewrite_inlines(&mut record.meta, &record_anchors, &heading_anchors);
        if let Some(uri) = pending {
            push_separator(&mut record.meta);
            record.meta.push(Inline::Text("\u{00a0}".to_string()));
            record.meta.push(Inline::Link {
                label: vec![Inline::Text("↗".to_string())],
                target: ViewLinkTarget::ObsidianUri(uri),
            });
        }
    }
    rewrite_blocks(&mut intro, &record_anchors, &heading_anchors);

    let mut view_anchors = Vec::new();
    let mut groups = Vec::new();
    let record_index_by_route = projected_records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.route.to_lowercase(), index))
        .collect::<HashMap<_, _>>();
    let track_root_routes = track_scope.as_ref().map(|scope| {
        if section_names.is_empty() {
            scope.direct_members.clone()
        } else {
            Vec::new()
        }
    });
    let root_records = track_root_routes
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter_map(|route| {
            record_index_by_route
                .get(&relative_member_route(route).to_lowercase())
                .copied()
        })
        .collect::<Vec<_>>();
    let grouped = match kind {
        EditionKind::Album => {
            edition.group_field.is_some()
                && (occupied_group_count(&edition) > 1
                    || edition.groups.iter().any(group_has_children))
        }
        EditionKind::Track => track_scope
            .as_ref()
            .is_some_and(|scope| !scope.groups.is_empty()),
        EditionKind::Record => false,
    };
    if kind == EditionKind::Album && grouped {
        groups = project_groups(
            &edition.groups,
            &record_index_by_route,
            &note.identity,
            &mut view_anchors,
            0,
            None,
        );
        let outlined = edition_is_outlined(&groups);
        assign_group_kickers(
            &mut groups,
            edition.plural.as_str(),
            outlined,
            false,
        );
    } else if kind == EditionKind::Track && grouped {
        let scope = track_scope.as_ref().expect("track scope is resolved");
        groups = project_groups(
            &scope.groups,
            &record_index_by_route,
            &note.identity,
            &mut view_anchors,
            0,
            Some(&scope.section_numbers.groups),
        );
        let outlined = edition_is_outlined(&groups);
        assign_group_kickers(
            &mut groups,
            edition.plural.as_str(),
            outlined,
            scope.numbered,
        );
    }

    for record in &projected_records {
        if matches!(kind, EditionKind::Album | EditionKind::Track) {
            view_anchors.push(record.anchor.clone());
        }
        collect_body_anchors(&record.body, &mut view_anchors);
    }
    collect_body_anchors(&intro, &mut view_anchors);
    deduplicate_anchors(&mut view_anchors);

    let shown_member_count = projected_records.len();
    let contents = matches!(kind, EditionKind::Album | EditionKind::Track)
        && shown_member_count >= 6;
    let empty_groups = if contents && section_names.is_empty() {
        let labels = track_scope.as_ref().map_or_else(
            || {
                edition
                    .empty_groups
                    .iter()
                    .map(empty_group_display)
                    .collect::<Vec<_>>()
            },
            |scope| {
                scope
                    .empty_groups
                    .iter()
                    .map(empty_group_display)
                    .collect::<Vec<_>>()
            },
        );
        (!labels.is_empty()).then(|| {
            format!(
                "No {} yet ({}): {}",
                edition.plural,
                labels.len(),
                labels.join(" · ")
            )
        })
    } else {
        None
    };
    let group_field = edition.group_field_label.as_deref();
    let mut masthead_meta = Vec::new();
    if kind == EditionKind::Album {
        masthead_meta.push(vec![Inline::Text(edition.tally.clone())]);
        if let Some(label) = group_field {
            masthead_meta
                .push(vec![Inline::Text(format!("Grouped by {label}"))]);
        }
        if shown_member_count != original_member_count {
            masthead_meta.push(vec![Inline::Text(format!(
                "Showing {shown_member_count} of {original_member_count} {}",
                edition.plural
            ))]);
        }
    } else if let Some(scope) = &track_scope {
        masthead_meta.push(vec![Inline::Text(scope.tally.clone())]);
        if shown_member_count != original_member_count {
            masthead_meta.push(vec![Inline::Text(format!(
                "Showing {shown_member_count} of {original_member_count} {}",
                edition.plural
            ))]);
        }
    } else if let Some(record) = projected_records.first()
        && !record.meta.is_empty()
    {
        masthead_meta.push(record.meta.clone());
    }
    let summary_text = if let Some(scope) = &track_scope {
        // Generated track-page bytes are only a route marker here. The
        // current declaration owns the printed choice meaning, including an
        // absent description; never revive a stale stored summary.
        scope.description.clone()
    } else {
        syntax
            .parsed
            .frontmatter
            .as_ref()
            .and_then(|front| front.metadata.get("summary"))
            .and_then(|value| value.as_str())
            .filter(|summary| !summary.trim().is_empty())
            .map(str::to_string)
    };
    let printed_legacy_omitted = selected_indices
        .iter()
        .filter_map(|index| edition.members.get(*index))
        .map(|member| member.legacy_omitted)
        .sum::<usize>();
    let printed_hidden_notes = selected_indices
        .iter()
        .filter_map(|index| edition.members.get(*index))
        .map(|member| member.hidden_notes)
        .sum::<usize>();
    let masthead_hidden = if show_hidden { 0 } else { printed_hidden_notes };
    let omitted =
        edition_masthead_omitted(masthead_hidden, printed_legacy_omitted)
            .map(|text| vec![Inline::Text(text)]);
    let kicker = match kind {
        EditionKind::Album => {
            format!("ALBUM · {}", edition.parent_crumb.to_uppercase())
        }
        EditionKind::Record => record_edition_kicker(
            &edition.title,
            selected_member.and_then(|index| edition.members.get(index)),
        ),
        EditionKind::Track => {
            let scope = track_scope.as_ref().expect("track scope is resolved");
            let mut kicker = format!(
                "TRACK · {} · {}",
                edition.title.to_uppercase(),
                scope.field_label.to_uppercase()
            );
            if !scope.ancestor_labels.is_empty() {
                kicker.push_str(" · ");
                kicker.push_str(
                    &scope.ancestor_labels.join(" › ").to_uppercase(),
                );
            }
            kicker
        }
    };
    let masthead = SnapshotMasthead {
        title: identity_title.clone(),
        kicker: vec![Inline::Text(kicker)],
        display_title: vec![Inline::Text(display_title.clone())],
        dek: summary_text.map(|summary| vec![Inline::Text(summary)]),
        meta: masthead_meta,
        stats: Vec::new(),
        omitted,
        snapshot_line: vec![Inline::Text(if let Some(scope) = &track_scope {
            format!(
                "Snapshot of {} · {} · {date_label}",
                scope.alias, note.identity.route
            )
        } else {
            format!(
                "Snapshot of {display_title} · {} · {date_label}",
                note.identity.route,
            )
        })],
        footer: vec![Inline::Text(format!("{display_title} · {date_label}"))],
        glyph_table: "glyphs.lua".to_string(),
        return_links: true,
    };

    let sources = edition
        .sources
        .iter()
        .map(|source| EditionSource {
            route: source.route.clone(),
            sha256: source.sha256.clone(),
        })
        .collect();
    // Choice values displayed as chips on printed cards, by field key. The
    // group field never classifies onto cards, so record editions add the
    // one visible record's group value for the Key's group entry.
    let mut used_choices: HashMap<String, HashSet<String>> = HashMap::new();
    for index in &selected_indices {
        let Some(member) = edition.members.get(*index) else {
            continue;
        };
        for field in
            &member_fields_for_edition(member, kind, track_scope.as_ref())
        {
            if let FieldDisplay::Choice { value, .. } = &field.display {
                used_choices
                    .entry(field.key.clone())
                    .or_default()
                    .insert(value.clone());
            }
        }
        if kind == EditionKind::Record
            && let (Some(group_key), Some(group_value)) = (
                edition.group_field.as_deref(),
                member.group_value.as_deref(),
            )
        {
            used_choices
                .entry(group_key.to_string())
                .or_default()
                .insert(group_value.to_string());
        }
    }
    let contents_rule = if contents && grouped {
        let key = match kind {
            EditionKind::Album => edition.group_field.as_deref(),
            EditionKind::Track => {
                track_scope.as_ref().map(|scope| scope.field.as_str())
            }
            EditionKind::Record => None,
        };
        key.and_then(|key| {
            edition
                .key_fields
                .iter()
                .find(|field| field.key == key)
                .and_then(|field| field.rule.clone())
                .filter(|rule| !rule.trim().is_empty())
        })
    } else {
        None
    };
    // Key entries stay in schema order. Album group fields and Track fields
    // are omitted because their meanings print as group ledes and the dek.
    let mut key = Vec::new();
    for field in &edition.key_fields {
        let is_group =
            edition.group_field.as_deref() == Some(field.key.as_str());
        let is_track = track_scope
            .as_ref()
            .is_some_and(|scope| scope.field == field.key);
        if (is_group && kind == EditionKind::Album) || is_track {
            continue;
        }
        let rows = field
            .values
            .iter()
            .filter(|value| {
                used_choices
                    .get(&field.key)
                    .is_some_and(|used| used.contains(&value.value))
            })
            .map(|value| KeyRow {
                value: value.value.clone(),
                label: value.label.clone(),
                crumbs: value.ancestors.clone(),
                description: value.description.clone(),
            })
            .collect::<Vec<_>>();
        if !used_choices.contains_key(&field.key) {
            continue;
        }
        if field.rule.is_some() || !rows.is_empty() {
            key.push(KeyField {
                label: field.label.clone(),
                rule: field.rule.clone(),
                rows,
            });
        }
    }
    let record_index = (kind == EditionKind::Record).then_some(0);
    let track_sections = if kind == EditionKind::Track {
        count_printed_track_sections(&groups)
    } else {
        0
    };
    let edition_view = EditionView {
        kind,
        digest: edition.digest.clone(),
        members: shown_member_count,
        sources,
        intro,
        contents,
        grouped,
        groups,
        records: projected_records,
        root_records,
        empty_groups,
        contents_rule,
        key,
        record_index,
    };
    validate_edition_coverage(&edition_view, selected_indices.len())?;
    let record_anchor_ids = edition_view
        .records
        .iter()
        .map(|record| record.anchor.id.clone())
        .collect();
    let group_plural = edition.group_field_label.as_deref().map(|label| {
        if label.ends_with('s') {
            label.to_string()
        } else {
            format!("{label}s")
        }
    });
    let album_summary = AlbumEditionSummary {
        kind,
        counters: edition.counters.clone(),
        record_anchor_ids,
        plural: edition.plural.clone(),
        group_plural,
        shown_members: selected_indices.len(),
        total_members: original_member_count,
        track_tally: track_scope.as_ref().map(|scope| scope.tally.clone()),
        track_sections,
        track_full: selected_indices
            .iter()
            .filter(|index| {
                edition.members.get(**index).is_some_and(|member| {
                    member_density_for_edition(
                        member,
                        kind,
                        track_scope.as_ref(),
                    ) == AlbumDensity::Full
                })
            })
            .count(),
        track_rows: selected_indices
            .iter()
            .filter(|index| {
                edition.members.get(**index).is_some_and(|member| {
                    member_density_for_edition(
                        member,
                        kind,
                        track_scope.as_ref(),
                    ) == AlbumDensity::Row
                })
            })
            .count(),
        track_bare: selected_indices
            .iter()
            .filter(|index| {
                edition.members.get(**index).is_some_and(|member| {
                    member_density_for_edition(
                        member,
                        kind,
                        track_scope.as_ref(),
                    ) == AlbumDensity::Bare
                })
            })
            .count(),
        hidden_notes: printed_hidden_notes,
        show_hidden,
    };
    let source_digest = edition.digest.clone();
    let source_kind = kind.as_str();
    let dated_stem = track_scope.as_ref().map_or_else(
        || {
            let source_stem = note
                .identity
                .route
                .rsplit('/')
                .next()
                .unwrap_or(&note.identity.route);
            format!("{source_stem}_{}", snapshot_date.format("%y%m%d"))
        },
        |scope| {
            format!(
                "{}_{}_{}_{}",
                edition.album_stem,
                scope.field,
                scope.value,
                snapshot_date.format("%y%m%d")
            )
        },
    );
    let view = SnapshotView {
        source: note.identity.clone(),
        masthead,
        preamble: Vec::new(),
        sections: Vec::new(),
        closed: None,
        assets,
        summary,
        warnings,
        edition: Some(edition_view),
        anchors: view_anchors,
    };
    let projection = SnapshotProjection {
        view,
        parsed_source: syntax.parsed.clone(),
        title_candidate: syntax.title_candidate.clone(),
    };
    Ok(Some(AlbumProjectionPlan {
        projection,
        display_title,
        identity_title,
        title_source,
        consumed_title_heading,
        source_digest,
        source_kind,
        album: album_summary,
        dated_stem,
    }))
}

fn merge_projection_result(
    summary: &mut SnapshotSummary,
    assets: &mut Vec<super::view::SnapshotAsset>,
    warnings: &mut Vec<SnapshotWarning>,
    projected: EditionBodyProjection,
) {
    summary.links.resolved += projected.summary.links.resolved;
    summary.links.unresolved += projected.summary.links.unresolved;
    summary.transclusions += projected.summary.transclusions;
    summary.guarded_omissions += projected.summary.guarded_omissions;
    summary.missing_images += projected.summary.missing_images;
    for asset in projected.assets {
        if !assets.iter().any(|existing| existing.id == asset.id) {
            assets.push(asset);
        }
    }
    summary.assets = assets.len() as u64;
    warnings.extend(projected.warnings);
}

fn occupied_group_count(edition: &AlbumEdition) -> usize {
    let mut groups = HashSet::new();
    for member in &edition.members {
        if member.needs_group {
            groups.insert("__needs".to_string());
        } else if let Some(value) = &member.group_value {
            groups.insert(value.clone());
        }
    }
    groups.len()
}

fn group_has_children(group: &super::album::AlbumEditionGroup) -> bool {
    !group.children.is_empty()
}

fn read_track_target<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    source: &[u8],
) -> Result<TrackEditionTarget, AlbumProjectionError> {
    use crate::native::projects::{
        frontmatter_value, parse_frontmatter, trim_yaml_scalar,
    };

    let unavailable =
        |reason: &str| AlbumProjectionError::track_unavailable(reason);
    let text = String::from_utf8_lossy(source);
    let Some(frontmatter) = parse_frontmatter(&text) else {
        return Err(unavailable("track frontmatter is missing"));
    };
    let Some(album_raw) = frontmatter_value(&frontmatter, "album") else {
        return Err(unavailable("track frontmatter has no album"));
    };
    let album_target = trim_yaml_scalar(album_raw).trim().to_owned();
    let resolved = store
        .vault_notes()
        .resolve_note(
            Path::new(&note.identity.vault_relative_path),
            &super::resolve::parse_link_target(&album_target),
        )
        .map_err(|_| unavailable("the album link does not resolve"))?;
    let album = source_identity(store.vault_root(), &resolved.canonical_path)
        .ok_or_else(|| unavailable("the album is outside the vault"))?;
    let album_bytes = store
        .read_canonical(&resolved.canonical_path, SourceRead::SUBJECT)
        .map_err(|_| unavailable("the album cannot be read"))?;
    if super::classify::classify_note_kind(&String::from_utf8_lossy(
        &album_bytes,
    )) != NoteKind::Album
    {
        return Err(unavailable("the linked note is not an album"));
    }
    let field = frontmatter_value(&frontmatter, "track_field")
        .map(trim_yaml_scalar)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| unavailable("track frontmatter has no track_field"))?
        .to_owned();
    let value = frontmatter_value(&frontmatter, "track_value")
        .map(trim_yaml_scalar)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| unavailable("track frontmatter has no track_value"))?
        .to_owned();
    Ok(TrackEditionTarget {
        album_route: album.route,
        field,
        value,
    })
}

fn resolve_track_scope(
    note: &ClassifiedNote,
    edition: &AlbumEdition,
    target: &TrackEditionTarget,
) -> Result<TrackEditionScope, AlbumProjectionError> {
    let declaration = &edition.track_model.declaration;
    let record_type = &edition.track_model.record_type;
    let unavailable =
        |reason: String| AlbumProjectionError::track_unavailable(reason);
    if !effective_track_fields(declaration)
        .iter()
        .any(|field| field.key == target.field)
    {
        return Err(unavailable(format!(
            "field {} has no tracks",
            target.field
        )));
    }
    if declaration.is_outline_held(&target.field) {
        return Err(unavailable(format!("{}'s outline is held", target.field)));
    }
    let field = record_type
        .field(&target.field)
        .expect("effective track fields are declared");
    let choice_exists = match &field.kind {
        crate::native::records::schema::FieldKind::Choices(choices) => {
            choices.iter().any(|choice| choice.value == target.value)
        }
        _ => false,
    };
    if !choice_exists || !track_key_is_effectively_safe(field, &target.value) {
        return Err(unavailable(format!(
            "{} is not a choice of {}",
            target.value, target.field
        )));
    }
    let ancestors = track_ancestors(declaration, &target.field, &target.value);
    let expected =
        track_path(&declaration.stem, &target.field, &ancestors, &target.value);
    let actual = Path::new(&note.identity.vault_relative_path);
    if actual != expected {
        return Err(unavailable(format!(
            "{} is not the canonical page for {}",
            actual.to_string_lossy().replace('\\', "/"),
            target.value
        )));
    }
    let membership = edition
        .track_model
        .memberships
        .iter()
        .find(|membership| {
            membership.field == target.field && membership.value == target.value
        })
        .ok_or_else(|| {
            unavailable(format!(
                "{} is not a choice of {}",
                target.value, target.field
            ))
        })?;
    let tracks = edition
        .track_model
        .memberships
        .iter()
        .filter(|membership| membership.field == target.field)
        .cloned()
        .collect::<Vec<_>>();
    let outline = if field.list {
        None
    } else {
        declaration.effective_outline(&target.field)
    };
    let children = chapter_children(outline, &target.value, &tracks);
    let alias = track_alias(declaration, record_type, membership);
    let description =
        track_choice_description(record_type, &target.field, &target.value);
    let tally = track_tally_head(
        declaration,
        record_type,
        membership,
        !children.is_empty(),
    );
    let ancestor_labels = outline
        .and_then(|outline| {
            outline.node(&target.value).map(|node| (outline, node))
        })
        .map(|(outline, node)| {
            node.ancestors
                .iter()
                .filter_map(|key| outline.node(key))
                .map(|node| node.label.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut member_routes = Vec::new();
    append_track_routes(membership, outline, &tracks, &mut member_routes);
    let direct_members = membership
        .direct_members
        .iter()
        .map(|member| member.path.clone())
        .collect::<Vec<_>>();
    let groups =
        track_edition_groups(record_type, outline, &tracks, &children, 0, &[]);
    let mut empty_groups = Vec::new();
    collect_empty_track_groups(
        outline,
        &tracks,
        &children,
        &[],
        &mut empty_groups,
    );
    let numbered = field.is_numbered();
    let section_numbers = if numbered {
        TrackNumbering {
            field: &target.field,
            story: edition.track_model.story.as_ref(),
            counter: SectionCounter::new(),
            numbers: TrackSectionNumbers::default(),
        }
        .assign(&direct_members, &groups)
    } else {
        TrackSectionNumbers::default()
    };
    Ok(TrackEditionScope {
        field: target.field.clone(),
        field_label: field.label.clone(),
        value: target.value.clone(),
        label: membership.label.clone(),
        alias,
        ancestor_labels,
        description,
        tally,
        groups,
        member_routes,
        empty_groups,
        total_members: membership.members.len(),
        direct_members,
        numbered,
        section_numbers,
    })
}

/// The member routes the track page at `page` (vault-relative) prints: its
/// own records, then each non-empty subtrack's, from the edition's own track
/// model. `None` when `page` is no canonical track page of `edition`.
pub(super) fn track_page_routes(
    edition: &AlbumEdition,
    page: &str,
) -> Option<Vec<String>> {
    let declaration = &edition.track_model.declaration;
    let memberships = &edition.track_model.memberships;
    let membership = memberships.iter().find(|membership| {
        let ancestors =
            track_ancestors(declaration, &membership.field, &membership.value);
        track_path(
            &declaration.stem,
            &membership.field,
            &ancestors,
            &membership.value,
        ) == Path::new(page)
    })?;
    let field = edition.track_model.record_type.field(&membership.field)?;
    let outline = if field.list {
        None
    } else {
        declaration.effective_outline(&membership.field)
    };
    let tracks = memberships
        .iter()
        .filter(|track| track.field == membership.field)
        .cloned()
        .collect::<Vec<_>>();
    let mut routes = Vec::new();
    append_track_routes(membership, outline, &tracks, &mut routes);
    Some(
        routes
            .iter()
            .map(|route| relative_member_route(route))
            .collect(),
    )
}

/// Gives a printed track the numbers its stored page shows.
struct TrackNumbering<'a> {
    field: &'a str,
    story: Option<&'a Story>,
    counter: SectionCounter,
    numbers: TrackSectionNumbers,
}

impl TrackNumbering<'_> {
    fn assign(
        mut self,
        direct_members: &[String],
        groups: &[AlbumEditionGroup],
    ) -> TrackSectionNumbers {
        self.number_records(direct_members, 1);
        self.number_groups(groups, 1);
        self.numbers
    }

    fn number_records(&mut self, paths: &[String], depth: usize) {
        for path in paths {
            let place = self
                .story
                .map_or(Place::Beat, |story| story.place_on(self.field, path));
            let depth = match place {
                Place::Beat => depth,
                Place::Fold => depth + 1,
                Place::Parked => continue,
            };
            if depth > MAX_NUMBERED_DEPTH {
                continue;
            }
            self.numbers.records.insert(
                relative_member_route(path).to_lowercase(),
                self.counter.next(depth),
            );
        }
    }

    fn number_groups(&mut self, groups: &[AlbumEditionGroup], depth: usize) {
        for group in groups {
            if depth <= MAX_NUMBERED_DEPTH {
                self.numbers
                    .groups
                    .insert(group.value.clone(), self.counter.next(depth));
            }
            if group.count == 0 {
                continue;
            }
            self.number_records(&group.members, depth + 1);
            self.number_groups(&group.children, depth + 1);
        }
    }
}

fn track_edition_groups(
    record_type: &crate::native::records::schema::RecordType,
    outline: Option<&crate::native::records::choice_outline::ChoiceOutline>,
    tracks: &[TrackMembership],
    children: &[&TrackMembership],
    depth: usize,
    ancestors: &[String],
) -> Vec<AlbumEditionGroup> {
    children
        .iter()
        .map(|child| {
            let child_tracks = chapter_children(outline, &child.value, tracks);
            let nested = track_edition_groups(
                record_type,
                outline,
                tracks,
                &child_tracks,
                depth + 1,
                &ancestors
                    .iter()
                    .cloned()
                    .chain(std::iter::once(child.label.clone()))
                    .collect::<Vec<_>>(),
            );
            AlbumEditionGroup {
                value: child.value.clone(),
                label: child.label.clone(),
                description: track_choice_description(
                    record_type,
                    &child.field,
                    &child.value,
                ),
                members: child
                    .direct_members
                    .iter()
                    .map(|member| member.path.clone())
                    .collect(),
                children: nested,
                depth,
                count: child.members.len(),
                ancestors: ancestors.to_vec(),
            }
        })
        .collect()
}

fn append_track_routes(
    membership: &TrackMembership,
    outline: Option<&crate::native::records::choice_outline::ChoiceOutline>,
    tracks: &[TrackMembership],
    routes: &mut Vec<String>,
) {
    routes.extend(
        membership
            .direct_members
            .iter()
            .map(|member| member.path.clone()),
    );
    for child in chapter_children(outline, &membership.value, tracks) {
        if child.members.is_empty() {
            continue;
        }
        append_track_routes(child, outline, tracks, routes);
    }
}

fn collect_empty_track_groups(
    outline: Option<&crate::native::records::choice_outline::ChoiceOutline>,
    tracks: &[TrackMembership],
    children: &[&TrackMembership],
    ancestors: &[String],
    output: &mut Vec<EmptyGroup>,
) {
    for child in children {
        if child.members.is_empty() {
            output.push(EmptyGroup {
                value: child.value.clone(),
                label: child.label.clone(),
                ancestors: ancestors.to_vec(),
            });
            continue;
        }
        let next_ancestors = ancestors
            .iter()
            .cloned()
            .chain(std::iter::once(child.label.clone()))
            .collect::<Vec<_>>();
        let nested = chapter_children(outline, &child.value, tracks);
        collect_empty_track_groups(
            outline,
            tracks,
            &nested,
            &next_ancestors,
            output,
        );
    }
}

fn member_indices_for_routes(
    edition: &AlbumEdition,
    routes: &[String],
) -> Vec<usize> {
    let by_route = edition
        .members
        .iter()
        .enumerate()
        .map(|(index, member)| (member.route.to_lowercase(), index))
        .collect::<HashMap<_, _>>();
    routes
        .iter()
        .filter_map(|route| {
            by_route
                .get(&relative_member_route(route).to_lowercase())
                .copied()
        })
        .collect()
}

fn relative_member_route(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(&path)
        .to_owned()
}

fn member_fields_for_edition(
    member: &AlbumMember,
    kind: EditionKind,
    track_scope: Option<&TrackEditionScope>,
) -> Vec<AlbumField> {
    if kind == EditionKind::Track {
        let track_field = track_scope
            .map(|scope| scope.field.as_str())
            .unwrap_or_default();
        member
            .all_fields
            .iter()
            .filter(|field| field.key != track_field)
            .cloned()
            .collect()
    } else {
        member.fields.clone()
    }
}

fn member_density_for_edition(
    member: &AlbumMember,
    kind: EditionKind,
    track_scope: Option<&TrackEditionScope>,
) -> AlbumDensity {
    let fields = member_fields_for_edition(member, kind, track_scope);
    if !member.body_text.trim().is_empty()
        || fields.iter().any(|field| {
            matches!(
                field.display,
                FieldDisplay::Featured { .. }
                    | FieldDisplay::FeaturedStub
                    | FieldDisplay::Cue { .. }
            )
        })
    {
        AlbumDensity::Full
    } else if !fields.is_empty() || member.hidden_notes > 0 {
        AlbumDensity::Row
    } else {
        AlbumDensity::Bare
    }
}

fn count_printed_track_sections(groups: &[EditionGroup]) -> usize {
    groups
        .iter()
        .map(|group| 1 + count_printed_track_sections(&group.children))
        .sum()
}

fn project_groups(
    source: &[AlbumEditionGroup],
    record_index_by_route: &HashMap<String, usize>,
    identity: &super::view::SourceIdentity,
    anchors: &mut Vec<SnapshotAnchor>,
    depth: usize,
    group_numbers: Option<&HashMap<String, String>>,
) -> Vec<EditionGroup> {
    source
        .iter()
        .filter_map(|group| {
            let records = group
                .members
                .iter()
                .filter_map(|route| {
                    record_index_by_route
                        .get(&relative_member_route(route).to_lowercase())
                        .copied()
                })
                .collect::<Vec<_>>();
            let children = project_groups(
                &group.children,
                record_index_by_route,
                identity,
                anchors,
                depth + 1,
                group_numbers,
            );
            if records.is_empty() && children.is_empty() {
                return None;
            }
            let count = records.len()
                + children.iter().map(|child| child.count).sum::<usize>();
            let anchor = group_anchor(identity, &group.value, anchors);
            Some(EditionGroup {
                label: group.label.clone(),
                value: group.value.clone(),
                anchor,
                kicker: String::new(),
                depth,
                count,
                ancestors: group.ancestors.clone(),
                records,
                children,
                description: group.description.clone(),
                section_number: group_numbers
                    .and_then(|map| map.get(&group.value).cloned()),
            })
        })
        .collect()
}

fn edition_is_outlined(groups: &[EditionGroup]) -> bool {
    groups.iter().any(|group| {
        !group.children.is_empty() || edition_is_outlined(&group.children)
    })
}

fn assign_group_kickers(
    groups: &mut [EditionGroup],
    plural: &str,
    outlined: bool,
    numbered: bool,
) {
    let sibling_count = groups.len();
    for (index, group) in groups.iter_mut().enumerate() {
        let tally = format!("{} {}", group.count, plural);
        let breadcrumb =
            outlined && group.depth > 0 && !group.ancestors.is_empty();
        group.kicker = if numbered {
            if breadcrumb {
                format!("{} › {}", group.ancestors.join(" › "), tally)
            } else {
                tally
            }
        } else if breadcrumb {
            format!(
                "{} › {} of {} · {}",
                group.ancestors.join(" › "),
                index + 1,
                sibling_count,
                tally
            )
        } else {
            format!("Section {} of {} · {}", index + 1, sibling_count, tally)
        };
        assign_group_kickers(&mut group.children, plural, outlined, numbered);
    }
}

fn group_matches_request(
    group: &AlbumEditionGroup,
    requested: &HashSet<String>,
) -> bool {
    requested.contains(&normalize_group_key(&group.label))
        || requested.contains(&normalize_group_key(&group.value))
        || (group.value == "__needs"
            && (requested.contains("needs")
                || requested.contains(&normalize_group_key(&group.label))))
}

fn collect_all_group_values(
    group: &AlbumEditionGroup,
    selected: &mut HashSet<String>,
) {
    selected.insert(group.value.clone());
    for child in &group.children {
        collect_all_group_values(child, selected);
    }
}

fn collect_selected_group_values(
    groups: &[AlbumEditionGroup],
    requested: &HashSet<String>,
    ancestor_selected: bool,
    selected: &mut HashSet<String>,
) {
    for group in groups {
        let matched =
            ancestor_selected || group_matches_request(group, requested);
        if matched {
            collect_all_group_values(group, selected);
        } else {
            collect_selected_group_values(
                &group.children,
                requested,
                false,
                selected,
            );
        }
    }
}

fn member_in_selected_groups(
    member: &AlbumMember,
    selected: &HashSet<String>,
) -> bool {
    if member.needs_group {
        selected.contains("__needs")
    } else {
        member
            .group_value
            .as_ref()
            .is_some_and(|value| selected.contains(value))
    }
}

fn outline_group_labels(groups: &[AlbumEditionGroup]) -> Vec<String> {
    let mut labels = Vec::new();
    let mut seen = HashSet::new();
    fn walk(
        groups: &[AlbumEditionGroup],
        labels: &mut Vec<String>,
        seen: &mut HashSet<String>,
    ) {
        for group in groups {
            if seen.insert(group.label.clone()) {
                labels.push(group.label.clone());
            }
            walk(&group.children, labels, seen);
        }
    }
    walk(groups, &mut labels, &mut seen);
    labels
}

fn empty_group_display(group: &EmptyGroup) -> String {
    if group.ancestors.is_empty() {
        group.label.clone()
    } else {
        format!("{} › {}", group.ancestors.join(" › "), group.label)
    }
}

fn record_edition_kicker(
    album_title: &str,
    member: Option<&AlbumMember>,
) -> String {
    match member.filter(|member| !member.group_path.is_empty()) {
        Some(member) => format!(
            "RECORD · {} · {}",
            album_title.to_uppercase(),
            member.group_path.join(" › ").to_uppercase()
        ),
        None => format!("RECORD · {}", album_title.to_uppercase()),
    }
}

fn group_anchor(
    source: &super::view::SourceIdentity,
    value: &str,
    all: &mut Vec<SnapshotAnchor>,
) -> SnapshotAnchor {
    let mut used = all
        .iter()
        .map(|anchor| anchor.id.clone())
        .collect::<HashSet<_>>();
    let id = unique_id("grp", value, &mut used);
    let anchor = SnapshotAnchor {
        identity: AnchorIdentity {
            source: source.clone(),
            kind: AnchorKind::Heading,
            fragment: format!("edition-group-{value}"),
        },
        id,
    };
    all.push(anchor.clone());
    anchor
}

fn record_anchor(
    source: &super::view::SourceIdentity,
    stem: &str,
    used: &mut HashSet<String>,
) -> SnapshotAnchor {
    SnapshotAnchor {
        identity: AnchorIdentity {
            source: source.clone(),
            kind: AnchorKind::Block,
            fragment: "edition-record".to_string(),
        },
        id: unique_id("rec", stem, used),
    }
}

fn unique_id(prefix: &str, value: &str, used: &mut HashSet<String>) -> String {
    let base = format!("{prefix}-{}", slug(value));
    let mut candidate = base.clone();
    let mut suffix = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

fn slug(value: &str) -> String {
    let mut output = String::new();
    let mut dash = false;
    for character in value.to_ascii_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            if dash && !output.is_empty() {
                output.push('-');
            }
            output.push(character);
            dash = false;
        } else {
            dash = true;
        }
    }
    if output.is_empty() {
        "item".to_string()
    } else {
        output
    }
}

/// Normalize a group label or value for `-S` matching: case-insensitive,
/// ignoring a leading emoji run and variation selectors.
fn normalize_group_key(value: &str) -> String {
    let trimmed = value.trim();
    // Strip leading non-alphanumeric symbols (emoji, punctuation, spaces)
    // and variation selector-16, then lowercase the remainder.
    let stripped: String = trimmed
        .chars()
        .skip_while(|ch| !ch.is_alphanumeric())
        .filter(|ch| *ch != '\u{fe0f}')
        .collect();
    stripped.trim().to_lowercase()
}

fn render_fields<L: SourceLoader>(
    store: &mut SourceStore<L>,
    attachments: &mut AttachmentIndex,
    member_identity: &SourceIdentity,
    member_bytes: &[u8],
    fields: &[AlbumField],
    vault_name: &str,
    settings: &SnapshotSettings,
    summary: &mut SnapshotSummary,
    assets: &mut Vec<SnapshotAsset>,
    warnings: &mut Vec<SnapshotWarning>,
) -> Result<(Vec<Inline>, Vec<EditionField>), String> {
    // Project Text-kind values through the same Obsidian inline projection
    // that record bodies use, with the record as the source identity.
    // Wikilinks render their alias or phrase, resolved targets become
    // obsidian:// links keeping any heading or block fragment, same-album
    // targets later fall to the existing rewrite into internal jumps, and
    // unresolved targets print their phrase as plain text with the same
    // warnings bodies get.
    let mut project_text = |text: &str| -> Result<Vec<Inline>, String> {
        let projected = project_edition_body(
            store,
            attachments,
            member_identity,
            member_bytes,
            text,
            settings,
        )?;
        let inlines = field_text_inlines(&projected.blocks);
        merge_projection_result(summary, assets, warnings, projected);
        Ok(if inlines.is_empty() {
            vec![Inline::Text(text.to_owned())]
        } else {
            inlines
        })
    };
    let mut meta = Vec::new();
    let mut cues = Vec::new();
    let mut featured = Vec::new();
    for field in fields {
        match &field.display {
            FieldDisplay::Choice {
                label, ancestors, ..
            } => {
                push_separator(&mut meta);
                meta.push(Inline::Chip(Chip {
                    content: vec![Inline::Text(label.clone())],
                    kind: ChipKind::Normal,
                    target: None,
                    crumbs: ancestors.clone(),
                }));
            }
            FieldDisplay::Featured { text } => featured.push(EditionField {
                label: field.label.clone(),
                content: vec![Inline::Text(text.clone())],
                missing: false,
            }),
            FieldDisplay::FeaturedStub => featured.push(EditionField {
                label: field.label.clone(),
                content: vec![Inline::Muted(vec![Inline::Emphasis(vec![
                    Inline::Text("Not written yet".to_string()),
                ])])],
                missing: true,
            }),
            FieldDisplay::Cue { text } => cues.push(EditionField {
                label: "Cue".to_string(),
                content: project_text(text)?,
                missing: false,
            }),
            FieldDisplay::MetaText { label, text } => {
                let inlines = project_text(text)?;
                push_separator(&mut meta);
                meta.push(Inline::Text(format!("{label} ")));
                meta.extend(inlines);
            }
            FieldDisplay::MetaNumber { label, raw, .. } => {
                push_separator(&mut meta);
                meta.push(Inline::Text(format!("{label} {raw}")));
            }
            FieldDisplay::MetaLink {
                label,
                phrase,
                target_route,
                ..
            } => {
                push_separator(&mut meta);
                let file = if target_route.ends_with(".md") {
                    target_route.clone()
                } else {
                    format!("{target_route}.md")
                };
                meta.push(Inline::Text(format!("{label} ")));
                meta.push(Inline::Link {
                    label: vec![Inline::Text(phrase.clone())],
                    target: ViewLinkTarget::ObsidianUri(obsidian_uri(
                        vault_name, &file,
                    )),
                });
            }
            FieldDisplay::MetaUrl { label, host, url } => {
                push_separator(&mut meta);
                meta.push(Inline::Text(format!("{label} ")));
                meta.push(Inline::Link {
                    label: vec![Inline::Text(format!("{host}\u{00a0}↗"))],
                    target: ViewLinkTarget::Url(url.clone()),
                });
            }
            FieldDisplay::MetaDate { label, date } => {
                push_separator(&mut meta);
                let shown = if label == "Added" {
                    format!("Added {}", date.format("%b %-d, %Y"))
                } else {
                    format!("{label} {}", date.format("%b %-d, %Y"))
                };
                meta.push(Inline::Text(shown));
            }
            FieldDisplay::MissingRequired { label } => {
                push_separator(&mut meta);
                meta.push(Inline::Muted(vec![Inline::Emphasis(vec![
                    Inline::Text(format!("{label} missing")),
                ])]));
            }
            FieldDisplay::Invalid { label, raw } => {
                push_separator(&mut meta);
                meta.push(Inline::Chip(Chip {
                    content: vec![Inline::Text("⚠".to_string())],
                    kind: ChipKind::Accent,
                    target: None,
                    crumbs: Vec::new(),
                }));
                meta.push(Inline::Text(format!(" {label} {raw}")));
            }
        }
    }
    // The cue says how the draft uses the record, so it reads first.
    cues.extend(featured);
    Ok((meta, cues))
}

fn field_text_inlines(blocks: &[Block]) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut first = true;
    for block in blocks {
        let inlines = match block {
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                inlines.clone()
            }
            _ => continue,
        };
        if inlines.is_empty() {
            continue;
        }
        if !first {
            out.push(Inline::Text(" ".to_string()));
        }
        out.extend(inlines);
        first = false;
    }
    out
}

fn push_separator(meta: &mut Vec<Inline>) {
    if !meta.is_empty() {
        meta.push(Inline::Text(" · ".to_string()));
    }
}

fn apply_dated_note_leads(blocks: &mut [Block], snapshot_date: NaiveDate) {
    for block in blocks {
        let Block::List {
            kind: super::view::ListKind::Unordered,
            items,
        } = block
        else {
            continue;
        };
        for item in items {
            let Some(Inline::Text(first)) = item.content.first_mut() else {
                continue;
            };
            let Some((date, rest)) = first.split_once(": ") else {
                continue;
            };
            let Ok(date) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
                continue;
            };
            let shown = if date.year() == snapshot_date.year() {
                date.format("%b %-d").to_string()
            } else {
                date.format("%b %-d, %Y").to_string()
            };
            let replacement = vec![
                Inline::Muted(vec![Inline::Text(shown)]),
                Inline::Text(format!(" {rest}")),
            ];
            item.content.splice(0..1, replacement);
        }
    }
}

fn namespace_body_headings(
    blocks: &mut Vec<Block>,
    record_stem: &str,
    used: &mut HashSet<String>,
) {
    for block in blocks.iter_mut() {
        match block {
            Block::Heading(heading) => {
                let text = inline_text(&heading.content);
                let base =
                    format!("rec-{}--{}", slug(record_stem), slug(&text));
                let mut id = base.clone();
                let mut suffix = 2;
                while !used.insert(id.clone()) {
                    id = format!("{base}-{suffix}");
                    suffix += 1;
                }
                let mut anchor = heading.anchor.clone();
                anchor.id = id.clone();
                *block = Block::MicroHeading {
                    anchor,
                    content: heading.content.clone(),
                };
            }
            Block::List { items, .. } => {
                for item in items {
                    namespace_body_headings(
                        &mut item.children,
                        record_stem,
                        used,
                    );
                }
            }
            Block::Task(task) => {
                namespace_body_headings(&mut task.children, record_stem, used)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Callout { blocks, .. }
            | Block::Compact { blocks } => {
                namespace_body_headings(blocks, record_stem, used)
            }
            _ => {}
        }
    }
}

fn inline_text(inlines: &[Inline]) -> String {
    let mut result = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => result.push_str(text),
            Inline::Emphasis(items)
            | Inline::Strong(items)
            | Inline::Muted(items)
            | Inline::Strike(items) => result.push_str(&inline_text(items)),
            Inline::Chip(chip) => result.push_str(&inline_text(&chip.content)),
            Inline::Link { label, .. } => result.push_str(&inline_text(label)),
            _ => {}
        }
    }
    result
}

fn collect_body_heading_anchors(
    blocks: &[Block],
    output: &mut HashMap<(String, String), SnapshotAnchor>,
) {
    for block in blocks {
        match block {
            Block::MicroHeading { anchor, .. } => {
                let fragment = match anchor.identity.kind {
                    AnchorKind::Heading => {
                        super::resolve::normalize_heading_key(
                            &anchor.identity.fragment,
                        )
                        .to_lowercase()
                    }
                    AnchorKind::Block => {
                        anchor.identity.fragment.to_lowercase()
                    }
                };
                output.insert(
                    (anchor.identity.source.route.to_lowercase(), fragment),
                    anchor.clone(),
                );
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_body_heading_anchors(&item.children, output);
                }
            }
            Block::Task(task) => {
                collect_body_heading_anchors(&task.children, output)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Callout { blocks, .. }
            | Block::Compact { blocks } => {
                collect_body_heading_anchors(blocks, output)
            }
            _ => {}
        }
    }
}

fn collect_body_anchors(blocks: &[Block], output: &mut Vec<SnapshotAnchor>) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::EmptyState(inlines) => {
                collect_inline_anchors(inlines, output);
            }
            Block::Heading(heading) => {
                output.push(heading.anchor.clone());
                collect_inline_anchors(&heading.content, output);
            }
            Block::MicroHeading { anchor, content } => {
                output.push(anchor.clone());
                collect_inline_anchors(content, output);
            }
            Block::Task(task) => {
                if let Some(anchor) = &task.anchor {
                    output.push(anchor.clone());
                }
                collect_inline_anchors(&task.content, output);
                for chip in &task.chips {
                    collect_inline_anchors(&chip.content, output);
                }
                collect_body_anchors(&task.children, output);
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_inline_anchors(&item.content, output);
                    collect_body_anchors(&item.children, output);
                }
            }
            Block::LabeledRow { label, items } => {
                collect_inline_anchors(label, output);
                for item in items {
                    collect_inline_anchors(item, output);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                collect_inline_anchors(label, output);
                if let Some(date) = date {
                    collect_inline_anchors(date, output);
                }
                collect_inline_anchors(content, output);
            }
            Block::MissingImage { label } => {
                collect_inline_anchors(label, output)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks } => collect_body_anchors(blocks, output),
            Block::Callout { title, blocks, .. } => {
                collect_inline_anchors(title, output);
                collect_body_anchors(blocks, output);
            }
            _ => {}
        }
    }
}

fn collect_inline_anchors(
    inlines: &[Inline],
    output: &mut Vec<SnapshotAnchor>,
) {
    for inline in inlines {
        match inline {
            Inline::Anchor(anchor) => output.push(anchor.clone()),
            Inline::Link { label, .. }
            | Inline::Emphasis(label)
            | Inline::Strong(label)
            | Inline::Strike(label)
            | Inline::Muted(label) => collect_inline_anchors(label, output),
            Inline::Chip(chip) => collect_inline_anchors(&chip.content, output),
            Inline::EmbeddedBlock(block) => collect_body_anchors(
                std::slice::from_ref(block.as_ref()),
                output,
            ),
            _ => {}
        }
    }
}

fn deduplicate_anchors(anchors: &mut Vec<SnapshotAnchor>) {
    let mut seen = HashSet::new();
    anchors.retain(|anchor| seen.insert(anchor.id.clone()));
}

fn validate_edition_coverage(
    edition: &EditionView,
    expected: usize,
) -> Result<(), String> {
    let mut routes = HashSet::new();
    if edition
        .records
        .iter()
        .any(|record| !routes.insert(record.route.to_lowercase()))
    {
        return Err(
            "internal album edition error: a record was projected more than once"
                .to_string(),
        );
    }
    if routes.len() != expected {
        return Err(
            "internal album edition error: a record is missing from the body"
                .to_string(),
        );
    }
    if edition.contents {
        let mut listed = if edition.grouped {
            edition
                .root_records
                .iter()
                .copied()
                .chain(group_record_indices(&edition.groups))
                .collect::<Vec<_>>()
        } else {
            (0..expected).collect()
        };
        listed.sort_unstable();
        if listed != (0..expected).collect::<Vec<_>>() {
            return Err(
                "internal album edition error: Contents must list every record exactly once"
                    .to_string(),
            );
        }
    }
    if edition.grouped {
        let mut grouped = edition
            .root_records
            .iter()
            .copied()
            .chain(group_record_indices(&edition.groups))
            .collect::<Vec<_>>();
        grouped.sort_unstable();
        if grouped != (0..expected).collect::<Vec<_>>() {
            return Err(
                "internal album edition error: each record must appear exactly once in its group"
                    .to_string(),
            );
        }
    }
    Ok(())
}

fn group_record_indices(groups: &[EditionGroup]) -> Vec<usize> {
    let mut records = Vec::new();
    for group in groups {
        records.extend(group.records.iter().copied());
        records.extend(group_record_indices(&group.children));
    }
    records
}

fn rewrite_blocks(
    blocks: &mut [Block],
    record_anchors: &HashMap<String, SnapshotAnchor>,
    heading_anchors: &HashMap<(String, String), SnapshotAnchor>,
) {
    for block in blocks {
        match block {
            Block::Paragraph(items) | Block::EmptyState(items) => {
                rewrite_inlines(items, record_anchors, heading_anchors)
            }
            Block::Heading(heading) => rewrite_inlines(
                &mut heading.content,
                record_anchors,
                heading_anchors,
            ),
            Block::MicroHeading { content, .. } => {
                rewrite_inlines(content, record_anchors, heading_anchors)
            }
            Block::List { items, .. } => {
                for item in items {
                    rewrite_inlines(
                        &mut item.content,
                        record_anchors,
                        heading_anchors,
                    );
                    rewrite_blocks(
                        &mut item.children,
                        record_anchors,
                        heading_anchors,
                    );
                }
            }
            Block::Task(task) => {
                rewrite_inlines(
                    &mut task.content,
                    record_anchors,
                    heading_anchors,
                );
                for chip in &mut task.chips {
                    rewrite_inlines(
                        &mut chip.content,
                        record_anchors,
                        heading_anchors,
                    );
                    rewrite_target(
                        &mut chip.target,
                        record_anchors,
                        heading_anchors,
                    );
                }
                rewrite_blocks(
                    &mut task.children,
                    record_anchors,
                    heading_anchors,
                );
            }
            Block::LabeledRow { label, items } => {
                rewrite_inlines(label, record_anchors, heading_anchors);
                for item in items {
                    rewrite_inlines(item, record_anchors, heading_anchors);
                }
            }
            Block::LogRow {
                label,
                date,
                content,
                ..
            } => {
                rewrite_inlines(label, record_anchors, heading_anchors);
                if let Some(date) = date {
                    rewrite_inlines(date, record_anchors, heading_anchors);
                }
                rewrite_inlines(content, record_anchors, heading_anchors);
            }
            Block::MissingImage { label } => {
                rewrite_inlines(label, record_anchors, heading_anchors)
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks } => {
                rewrite_blocks(blocks, record_anchors, heading_anchors)
            }
            Block::Callout { title, blocks, .. } => {
                rewrite_inlines(title, record_anchors, heading_anchors);
                rewrite_blocks(blocks, record_anchors, heading_anchors);
            }
            _ => {}
        }
    }
}

fn rewrite_inlines(
    inlines: &mut [Inline],
    record_anchors: &HashMap<String, SnapshotAnchor>,
    heading_anchors: &HashMap<(String, String), SnapshotAnchor>,
) {
    for inline in inlines {
        match inline {
            Inline::Link { label, target } => {
                rewrite_inlines(label, record_anchors, heading_anchors);
                rewrite_target_value(target, record_anchors, heading_anchors);
            }
            Inline::Chip(chip) => {
                rewrite_inlines(
                    &mut chip.content,
                    record_anchors,
                    heading_anchors,
                );
                rewrite_target(
                    &mut chip.target,
                    record_anchors,
                    heading_anchors,
                );
            }
            Inline::Emphasis(items)
            | Inline::Strong(items)
            | Inline::Strike(items)
            | Inline::Muted(items) => {
                rewrite_inlines(items, record_anchors, heading_anchors)
            }
            Inline::EmbeddedBlock(block) => rewrite_blocks(
                std::slice::from_mut(block.as_mut()),
                record_anchors,
                heading_anchors,
            ),
            _ => {}
        }
    }
}

fn rewrite_target(
    target: &mut Option<ViewLinkTarget>,
    record_anchors: &HashMap<String, SnapshotAnchor>,
    heading_anchors: &HashMap<(String, String), SnapshotAnchor>,
) {
    if let Some(target) = target {
        rewrite_target_value(target, record_anchors, heading_anchors);
    }
}

fn rewrite_target_value(
    target: &mut ViewLinkTarget,
    record_anchors: &HashMap<String, SnapshotAnchor>,
    heading_anchors: &HashMap<(String, String), SnapshotAnchor>,
) {
    let ViewLinkTarget::ObsidianUri(uri) = target else {
        return;
    };
    let Some((route, fragment)) = route_and_fragment(uri) else {
        return;
    };
    let route_key = route.to_lowercase();
    let anchor = if let Some(fragment) = fragment {
        let normalized = if let Some(block) = fragment.strip_prefix('^') {
            block.to_lowercase()
        } else {
            super::resolve::normalize_heading_key(&fragment).to_lowercase()
        };
        heading_anchors
            .get(&(route_key.clone(), normalized.clone()))
            .or_else(|| {
                heading_anchors.iter().find_map(
                    |((route, fragment), anchor)| {
                        (route == &route_key && fragment == &normalized)
                            .then_some(anchor)
                    },
                )
            })
    } else {
        record_anchors.get(&route_key)
    };
    if let Some(anchor) = anchor {
        *target = ViewLinkTarget::Internal(anchor.identity.clone());
    }
}

fn route_and_fragment(uri: &str) -> Option<(String, Option<String>)> {
    let encoded = uri.split_once("&file=")?.1.split('&').next()?;
    let decoded =
        crate::native::highlights_ref::clip_url::percent_decode(encoded);
    let (route, fragment) = decoded
        .split_once('#')
        .map_or((decoded.as_str(), None), |(route, fragment)| {
            (route, Some(fragment.to_string()))
        });
    let route = route
        .strip_suffix(".md")
        .or_else(|| route.strip_suffix(".MD"))
        .unwrap_or(route)
        .to_string();
    Some((route, fragment))
}

use chrono::Datelike;

#[cfg(test)]
pub(super) mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use crate::native::{
        albums::{
            grouping::GroupingRecord,
            parse_album_declaration,
            tracks::{
                effective_track_fields, project_track_membership,
                render_track_with_cache, TrackBodyCache,
            },
            walk::album_walk_order,
        },
        highlights_ref::note_snapshot::{
            classify_target, project_obsidian_syntax,
            serialize_projected_markdown, SnapshotTarget, SourceStore,
        },
        records::catalog::IndexedFieldValue,
    };
    use std::{collections::HashMap, path::Path};

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 12, 3) {
        Some(date) => date,
        None => panic!("snapshot date"),
    };

    fn album_file() -> String {
        "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A synthetic grouped collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  dated_notes: true\n  fields:\n    section:\n      required: true\n      values:\n        memory: \"🧠 Memory\"\n        tools: \"🛠️ Tools\"\n        art: \"🎨 Art\"\n    status:\n      values:\n        seed: \"🌱 Seed\"\n        draft: \"📝 Draft\"\n    claim: {}\n    district: {}\n---\n# 📇 Synthetic Album\n\nThe album intro.\n"
            .to_string()
    }

    pub(in crate::native::highlights_ref::note_snapshot) fn record(
        title: &str,
        section: &str,
        status: Option<&str>,
        claim: &str,
        body: &str,
    ) -> String {
        let mut frontmatter = format!(
            "---\ntype: [[record]]\ntitle: \"{title}\"\nparent: [[eat]]\nsection: {section}\n"
        );
        if let Some(status) = status {
            frontmatter.push_str(&format!("status: {status}\n"));
        }
        if !claim.is_empty() {
            frontmatter.push_str(&format!("claim: {claim}\n"));
        }
        frontmatter.push_str("---\n");
        format!("{frontmatter}{body}")
    }

    pub(in crate::native::highlights_ref::note_snapshot) fn track_page(
        field: &str,
        value: &str,
        summary: &str,
    ) -> String {
        format!(
            "---\ntype: [[track]]\nparent: [[eat]]\nalbum: [[eat]]\ntrack_field: {field}\ntrack_value: {value}\ntitle: \"Stored {value}\"\nsummary: \"{summary}\"\n---\n# Stored {value}\n"
        )
    }

    fn yaml_scalar(text: &str, key: &str) -> Option<String> {
        let prefix = format!("{key}:");
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix(&prefix) else {
                continue;
            };
            let value = rest.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
        None
    }

    fn grouping_from_record_markdown(
        path: &str,
        text: &str,
    ) -> Option<GroupingRecord> {
        if !path.starts_with("eat/")
            || path.contains("/tracks/")
            || path == "eat.md"
            || !path.ends_with(".md")
        {
            return None;
        }
        let title = yaml_scalar(text, "title")?;
        let mut fields = Vec::new();
        for key in ["section", "status", "claim", "verdict", "tags", "slot"] {
            if let Some(value) = yaml_field(text, key) {
                fields.push((key.to_string(), value));
            }
        }
        Some(GroupingRecord {
            path: path.to_owned(),
            stem: Path::new(path).file_stem()?.to_string_lossy().into_owned(),
            title,
            created: None,
            fields,
        })
    }

    fn yaml_field(text: &str, key: &str) -> Option<IndexedFieldValue> {
        let prefix = format!("{key}:");
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let Some(rest) = line.trim().strip_prefix(&prefix) else {
                continue;
            };
            let rest = rest.trim();
            if rest.is_empty() {
                let mut items = Vec::new();
                while let Some(next) = lines.peek() {
                    let trimmed = next.trim();
                    let Some(item) = trimmed.strip_prefix("- ") else {
                        break;
                    };
                    items.push(item.trim().trim_matches('"').to_owned());
                    lines.next();
                }
                if items.is_empty() {
                    return None;
                }
                return Some(IndexedFieldValue::List(items));
            }
            let value = rest.trim_matches('"');
            if value.starts_with('[') && value.ends_with(']') {
                let items = value[1..value.len() - 1]
                    .split(',')
                    .map(|item| item.trim().trim_matches('"').to_string())
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>();
                return Some(IndexedFieldValue::List(items));
            }
            if !value.is_empty() {
                return Some(IndexedFieldValue::Scalar(value.to_owned()));
            }
        }
        None
    }

    fn stored_page_record_stems(rendered: &str, album: &str) -> Vec<String> {
        let prefix = format!("[[{album}/");
        rendered
            .lines()
            .filter_map(|line| {
                let start = line.find(&prefix)?;
                let rest = &line[start + prefix.len()..];
                let (stem, tail) = rest.split_once('|')?;
                tail.starts_with("↗ ").then(|| stem.to_owned())
            })
            .collect()
    }

    fn edition_record_stems(plan: &AlbumProjectionPlan) -> Vec<String> {
        plan.projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .records
            .iter()
            .map(|record| {
                record
                    .route
                    .rsplit('/')
                    .next()
                    .unwrap_or(&record.route)
                    .to_owned()
            })
            .collect()
    }

    fn rendered_track_page(
        files: &[(String, String)],
        field: &str,
        value: &str,
    ) -> String {
        let album_text = files
            .iter()
            .find(|(path, _)| path == "eat.md")
            .map(|(_, text)| text.as_str())
            .expect("album fixture");
        let declaration =
            parse_album_declaration(Path::new("eat.md"), album_text)
                .expect("album declaration");
        let mut member_texts = HashMap::new();
        let mut grouping = Vec::new();
        for (path, text) in files {
            if let Some(record) = grouping_from_record_markdown(path, text) {
                member_texts.insert(path.clone(), text.clone());
                grouping.push(record);
            }
        }
        let fields = effective_track_fields(&declaration);
        let walk_paths = album_walk_order(&declaration, &grouping);
        let memberships = project_track_membership(
            &declaration,
            &fields,
            &grouping,
            &walk_paths,
        );
        let membership = memberships
            .iter()
            .find(|membership| {
                membership.field == field && membership.value == value
            })
            .expect("track membership");
        let record_type =
            declaration.record_type.as_ref().expect("album record type");
        let field_memberships = memberships
            .iter()
            .filter(|item| item.field == field)
            .cloned()
            .collect::<Vec<_>>();
        let mut cache = TrackBodyCache::new();
        render_track_with_cache(
            &declaration,
            record_type,
            membership,
            &member_texts,
            &field_memberships,
            &grouping,
            None,
            &mut cache,
        )
    }

    pub(in crate::native::highlights_ref::note_snapshot) fn synthetic_files(
    ) -> Vec<(String, String)> {
        let long_claim = "A careful claim contains a literal \\< sign and remains readable after the field serializer escapes it exactly once."
            .to_string();
        let r1_base = record(
            "Long Claim",
            "memory",
            Some("seed"),
            &format!("|\n  {long_claim}"),
            "## Details\nA heading target for same-album fragment links.\n",
        );
        let r1_with_district = r1_base.replace(
            "section: memory\n",
            "section: memory\ndistrict: \"[[Area#^z-241117-0b|cranford]] and [[eat/r2]]\"\n",
        );
        vec![
            ("Area.md".to_string(), "---\ntype: [[area]]\n---\n# Food\n".to_string()),
            ("eat.md".to_string(), album_file()),
            ("eat/r1.md".to_string(), r1_with_district),
            (
                "eat/r2.md".to_string(),
                record("Claim Stub", "memory", Some("draft"), "...", ""),
            ),
            (
                "eat/r3.md".to_string(),
                record(
                    "Body Card",
                    "tools",
                    Some("seed"),
                    "",
                    "[[eat|↑ Eat]]\n\n- 2025-12-01: dated note lead\n\n## Body Details\nA same-album jump to [[eat/r1]] and a fragment jump to [[eat/r1#Details]].\n\n```rust\nfn sample() {}\n```\n\n![Cover](cover.svg)\n\n## Source\n\n```text\nlegacy source dump\n```\n",
                ),
            ),
            (
                "eat/r4.md".to_string(),
                record("Compact Row", "tools", Some("draft"), "", ""),
            ),
            (
                "eat/r5.md".to_string(),
                record("Bare Row", "tools", None, "", ""),
            ),
            (
                "eat/r6.md".to_string(),
                "---\ntitle: [broken\n---\n# Invalid YAML Record\n".to_string(),
            ),
            (
                "eat/cover.svg".to_string(),
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\"/></svg>\n".to_string(),
            ),
        ]
    }

    fn project_fixture(
        files: Vec<(String, String)>,
        target: &str,
    ) -> (String, AlbumProjectionPlan) {
        project_fixture_with(files, target, &[], false)
    }

    fn project_fixture_with_sections(
        files: Vec<(String, String)>,
        target: &str,
        section_names: &[String],
    ) -> (String, AlbumProjectionPlan) {
        project_fixture_with(files, target, section_names, false)
    }

    fn project_fixture_show_hidden(
        files: Vec<(String, String)>,
        target: &str,
    ) -> (String, AlbumProjectionPlan) {
        project_fixture_with(files, target, &[], true)
    }

    fn project_fixture_with(
        files: Vec<(String, String)>,
        target: &str,
        section_names: &[String],
        show_hidden: bool,
    ) -> (String, AlbumProjectionPlan) {
        try_project_fixture_with(files, target, section_names, show_hidden)
            .expect("project album edition")
    }

    fn try_project_fixture_with_sections(
        files: Vec<(String, String)>,
        target: &str,
        section_names: &[String],
    ) -> Result<(String, AlbumProjectionPlan), String> {
        try_project_fixture_with(files, target, section_names, false)
    }

    fn try_project_fixture_with(
        files: Vec<(String, String)>,
        target: &str,
        section_names: &[String],
        show_hidden: bool,
    ) -> Result<(String, AlbumProjectionPlan), String> {
        let temp = tempfile::tempdir().expect("vault fixture");
        for (relative, text) in files {
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().expect("parent"))
                .expect("make parent");
            fs::write(path, text).expect("write fixture");
        }
        let root = temp.path().canonicalize().expect("canonical root");
        let mut store = SourceStore::open(&root).expect("open source store");
        let display_path = root.join(target).to_string_lossy().into_owned();
        let note = match classify_target(&mut store, &display_path)
            .map_err(|error| error.to_string())?
        {
            SnapshotTarget::VaultNote(note) => note,
            other => return Err(format!("expected vault note, got {other:?}")),
        };
        let mut attachments = AttachmentIndex::new(root.clone());
        let settings = SnapshotSettings::read(&root);
        let syntax = project_obsidian_syntax(
            &mut store,
            &mut attachments,
            &note.identity,
            &settings,
        )?;
        let stem = target
            .rsplit('/')
            .next()
            .unwrap()
            .strip_suffix(".md")
            .unwrap_or(target);
        let title = super::super::plan::select_title(&syntax, stem, None);
        let Some(projection) = project_album_snapshot(
            &mut store,
            &note,
            &settings,
            DATE,
            None,
            false,
            show_hidden,
            section_names,
            &syntax,
            title,
        )
        .map_err(|error| error.to_string())?
        else {
            return Err("expected edition route".to_string());
        };
        let output = serialize_projected_markdown(&projection.projection.view)
            .map_err(|error| error.to_string())?;
        let normalized = output.replace(
            &format!(
                "vault={}",
                super::super::resolve::percent_encode(store.vault_name())
            ),
            "vault=VAULT",
        );
        Ok((normalized, projection))
    }

    fn nested_album_file() -> String {
        "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A nested collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      values:\n        macros: {label: \"📜 Macros\", parent: what}\n        what: {label: \"🧱 What\"}\n        inner: {label: \"🧩 Inner\", parent: macros}\n        extra: {label: \"✨ Extra\"}\n        extra_child: {label: \"📦 Box\", parent: extra}\n        art: {label: \"🎨 Art\"}\n    status:\n      values:\n        seed: {label: \"🌱 Seed\"}\n        draft: {label: \"📝 Draft\", parent: seed}\n    claim: {}\n---\n# Nested Album\n\nThe nested intro.\n"
            .to_string()
    }

    fn nested_files() -> Vec<(String, String)> {
        vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            ("eat.md".to_string(), nested_album_file()),
            (
                "eat/r1.md".to_string(),
                record(
                    "What Full",
                    "what",
                    Some("seed"),
                    "What full claim is long enough to count as featured prose for the nested print fixture.",
                    "",
                ),
            ),
            (
                "eat/r2.md".to_string(),
                record("What Row", "what", Some("draft"), "", ""),
            ),
            (
                "eat/r3.md".to_string(),
                record("Macros Card", "macros", Some("seed"), "", ""),
            ),
            (
                "eat/r4.md".to_string(),
                record("Inner Card", "inner", Some("seed"), "", ""),
            ),
            (
                "eat/r5.md".to_string(),
                record("Box Card", "extra_child", Some("seed"), "", ""),
            ),
            (
                "eat/r6.md".to_string(),
                record("What Extra", "what", Some("seed"), "", ""),
            ),
        ]
    }

    fn with_numbered_section(album: &str) -> String {
        album.replace(
            "    section:\n      required: true\n",
            "    section:\n      required: true\n      numbered: true\n",
        )
    }

    fn numbered_nested_files() -> Vec<(String, String)> {
        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = with_numbered_section(&album.1)
            .replace(
                "        macros: {label: \"📜 Macros\", parent: what}",
                concat!(
                    "        gap: {label: \"🕳️ Gap\", parent: what}\n",
                    "        macros: {label: \"📜 Macros\", parent: what}",
                ),
            )
            .replace(
                "        extra: {label: \"✨ Extra\"}",
                "        extra: {label: \"✨ Extra\", parent: what}",
            )
            .replace(
                "        art: {label: \"🎨 Art\"}",
                concat!(
                    "        art: {label: \"🎨 Art\"}\n",
                    "        tools: {label: \"🛠️ Tools\", parent: what}",
                ),
            );
        let r1 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r1.md")
            .expect("r1");
        r1.1 = record(
            "What Full",
            "what",
            Some("seed"),
            "What full claim is long enough to count as featured prose for the nested print fixture.",
            "## Notes\n\nKeep the surface wide.\n\n## 1. Setup\n\nBody setup stays literal.\n",
        );
        let r6 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r6.md")
            .expect("r6");
        r6.1 = record("1. Introduction", "what", Some("seed"), "", "");
        let r5 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r5.md")
            .expect("r5");
        r5.1 = record(
            "1. Introduction",
            "tools",
            Some("seed"),
            "Tools full claim is long enough to count as featured prose for the numbered track fixture.",
            "",
        );
        files.push((
            "eat/r7.md".to_string(),
            record("30 Burger", "tools", Some("draft"), "", ""),
        ));
        files.push((
            "eat/r8.md".to_string(),
            record("9", "tools", None, "", ""),
        ));
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/macros.md".to_string(),
            track_page("section", "macros", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/macros/inner.md".to_string(),
            track_page("section", "inner", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/tools.md".to_string(),
            track_page("section", "tools", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/art.md".to_string(),
            track_page("section", "art", "Stored summary."),
        ));
        files
    }

    fn wikilink_target(line: &str) -> Option<String> {
        let start = line.find("[[")?;
        let rest = &line[start + 2..];
        let end = rest.find('|').or_else(|| rest.find("]]"))?;
        Some(rest[..end].to_owned())
    }

    fn stored_outline_tokens(
        rendered: &str,
    ) -> (HashMap<String, String>, HashMap<String, String>) {
        use crate::native::markdown::section_number::strip_section_number;
        let mut groups = HashMap::new();
        let mut records = HashMap::new();
        let lines: Vec<&str> = rendered.lines().collect();
        let mut index = 0;
        while index < lines.len() {
            let line = lines[index];
            let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
            if (1..=6).contains(&hashes)
                && line.as_bytes().get(hashes) == Some(&b' ')
            {
                let title = line[hashes + 1..].trim();
                if let Some(token) = strip_section_number(title).token {
                    for next in &lines[index + 1..] {
                        if next.starts_with('#') {
                            break;
                        }
                        let Some(path) = wikilink_target(next) else {
                            continue;
                        };
                        if next.contains("|↗") {
                            records.insert(path, token.to_owned());
                            break;
                        }
                        if next.contains("|↓") {
                            let value = path
                                .rsplit('/')
                                .next()
                                .unwrap_or(&path)
                                .to_owned();
                            groups.insert(value, token.to_owned());
                            break;
                        }
                    }
                }
            }
            index += 1;
        }
        (groups, records)
    }

    fn edition_outline_tokens(
        plan: &AlbumProjectionPlan,
    ) -> (HashMap<String, String>, HashMap<String, String>) {
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let mut groups = HashMap::new();
        let mut records = HashMap::new();
        for record in &edition.records {
            if let Some(token) = &record.section_number {
                records.insert(record.route.clone(), token.clone());
            }
        }
        fn walk(
            source: &[EditionGroup],
            groups: &mut HashMap<String, String>,
            records: &mut HashMap<String, String>,
            edition: &EditionView,
        ) {
            for group in source {
                if let Some(token) = &group.section_number {
                    groups.insert(group.value.clone(), token.clone());
                }
                for index in &group.records {
                    if let Some(record) = edition.records.get(*index)
                        && let Some(token) = &record.section_number
                    {
                        records.insert(record.route.clone(), token.clone());
                    }
                }
                walk(&group.children, groups, records, edition);
            }
        }
        walk(&edition.groups, &mut groups, &mut records, edition);
        (groups, records)
    }

    fn assert_edition_matches_stored_tokens(
        files: &[(String, String)],
        field: &str,
        value: &str,
        plan: &AlbumProjectionPlan,
    ) {
        let stored = rendered_track_page(files, field, value);
        let (stored_groups, stored_records) = stored_outline_tokens(&stored);
        let (edition_groups, edition_records) = edition_outline_tokens(plan);
        for (route, token) in &edition_records {
            assert_eq!(
                stored_records.get(route),
                Some(token),
                "record {route} token {token} missing from stored page:\n{stored}"
            );
        }
        for (value, token) in &edition_groups {
            assert_eq!(
                stored_groups.get(value),
                Some(token),
                "group {value} token {token} missing from stored page:\n{stored}"
            );
        }
        for (route, token) in &stored_records {
            if edition_records.contains_key(route) {
                continue;
            }
            panic!(
                "stored record {route} token {token} is missing from the edition"
            );
        }
    }

    fn assert_golden(actual: &str, name: &str) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot")
            .join(format!("{name}.projected.md"));
        if std::env::var_os("BOB_UPDATE_GOLDENS").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            fs::write(&path, actual).expect("write album projection golden");
            return;
        }
        let expected = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("read album projection golden {}: {error}", path.display());
        });
        assert_eq!(
            actual,
            expected,
            "album projection golden: {}",
            path.display()
        );
    }

    #[test]
    fn album_synthetic_projection_golden() {
        let (output, plan) = project_fixture(synthetic_files(), "eat.md");
        assert_eq!(plan.source_kind, "album");
        assert_eq!(plan.album.kind, EditionKind::Album);
        assert_eq!(plan.album.record_anchor_ids.len(), 6);
        assert!(output.contains("bob-kind: album"));
        assert!(!output.contains("legacy source dump"));
        assert!(output.contains("#rec-r1"));
        assert!(output.contains("#rec-r1--details"));
        assert_golden(&output, "album-synthetic");
    }

    #[test]
    fn nested_choice_groups_project_as_nested_edition_chapters() {
        let mut files = synthetic_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "memory: \"🧠 Memory\"",
            "memory: {label: \"🧠 Memory\"}\n        nested: {label: Nested, parent: memory}",
        );
        files.push((
            "eat/r7.md".to_string(),
            record("Nested Record", "nested", Some("seed"), "", ""),
        ));

        let (output, plan) = project_fixture(files, "eat.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let parent = edition
            .groups
            .iter()
            .find(|group| group.value == "memory")
            .expect("parent chapter");
        assert_eq!(parent.children.len(), 1);
        assert_eq!(parent.children[0].value, "nested");
        assert!(output.contains("# 🧠 Memory {#grp-memory"));
        assert!(output.contains("## Nested {#grp-nested"));
        assert!(output.contains("### Nested Record {#rec-r7"));
        assert!(
            output.matches("Nested").count() >= 2,
            "nested section is linked from Contents and rendered as a chapter"
        );
        assert_eq!(
            edition
                .groups
                .iter()
                .flat_map(|group| group.children.iter())
                .filter(|group| group.anchor.id == "grp-nested")
                .count(),
            1
        );
    }

    #[test]
    fn described_edition_groups_render_italic_ledes() {
        let mut files = synthetic_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "memory: \"🧠 Memory\"",
            "memory: {label: \"🧠 Memory\", description: \"How agents remember.\"}",
        );
        let (output, plan) = project_fixture(files, "eat.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let memory = edition
            .groups
            .iter()
            .find(|group| group.value == "memory")
            .expect("memory group");
        assert_eq!(memory.description.as_deref(), Some("How agents remember."));
        let tools = edition
            .groups
            .iter()
            .find(|group| group.value == "tools")
            .expect("tools group");
        assert_eq!(tools.description, None);
        let heading = output
            .find("# 🧠 Memory {#grp-memory")
            .expect("memory heading");
        let after = &output[heading..];
        assert!(
            after.contains("[How agents remember\\.]{.bob-lede}"),
            "described edition group carries its styled lede, got:\n{after}"
        );
        let tools_heading = output
            .find("# 🛠️ Tools {#grp-tools")
            .expect("tools heading");
        let tools_after = &output[tools_heading..];
        let tools_next = tools_after.find("#rec-").unwrap_or(tools_after.len());
        assert!(
            !tools_after[..tools_next].contains("bob-lede"),
            "undescribed edition group renders byte-identical"
        );
    }

    fn described_files() -> Vec<(String, String)> {
        let album = "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A described collection.\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  dated_notes: true\n  fields:\n    section:\n      required: true\n      description: \"Pick the section the zettel argues\"\n      values:\n        memory: {label: \"🧠 Memory\", description: \"How agents remember\"}\n        tools: {label: \"🛠️ Tools\"}\n        art: {label: \"🎨 Art\", description: \"An empty described group\"}\n    status:\n      description: \"Climb the ladder as it earns it\"\n      values:\n        seed: {label: \"🌱 Seed\", description: \"A title and a real claim\"}\n        draft: {label: \"📝 Draft\", parent: seed, description: \"Prose exists but is not placed\"}\n        later: {label: \"Later\"}\n    verdict:\n      description: \"The verdict on the zettel\"\n      values:\n        kept: \"Kept\"\n        cut: \"Cut\"\n    claim: {}\n---\n# 📇 Described Album\n\nThe described intro.\n"
            .to_string();
        let long_claim =
            "A careful claim contains a literal \\< sign.".to_string();
        vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            ("eat.md".to_string(), album),
            (
                "eat/r1.md".to_string(),
                described_record(
                    "Long Claim",
                    "memory",
                    Some("seed"),
                    Some("kept"),
                    &format!("|\n  {long_claim}"),
                    "A body with prose.\n",
                ),
            ),
            (
                "eat/r2.md".to_string(),
                described_record(
                    "Claim Stub",
                    "memory",
                    Some("draft"),
                    Some("cut"),
                    "...",
                    "",
                ),
            ),
            (
                "eat/r3.md".to_string(),
                described_record(
                    "Body Card",
                    "tools",
                    Some("seed"),
                    None,
                    "",
                    "A tools body with prose.\n",
                ),
            ),
            (
                "eat/r4.md".to_string(),
                described_record(
                    "Compact Row",
                    "tools",
                    Some("later"),
                    None,
                    "",
                    "",
                ),
            ),
            (
                "eat/r5.md".to_string(),
                described_record("Bare Row", "tools", None, None, "", ""),
            ),
            (
                "eat/r6.md".to_string(),
                "---\ntitle: [broken\n---\n# Invalid YAML Record\n".to_string(),
            ),
        ]
    }

    fn described_record(
        title: &str,
        section: &str,
        status: Option<&str>,
        verdict: Option<&str>,
        claim: &str,
        body: &str,
    ) -> String {
        let mut frontmatter = format!(
            "---\ntype: [[record]]\ntitle: \"{title}\"\nparent: [[eat]]\nsection: {section}\n"
        );
        if let Some(status) = status {
            frontmatter.push_str(&format!("status: {status}\n"));
        }
        if let Some(verdict) = verdict {
            frontmatter.push_str(&format!("verdict: {verdict}\n"));
        }
        if !claim.is_empty() {
            frontmatter.push_str(&format!("claim: {claim}\n"));
        }
        frontmatter.push_str("---\n");
        format!("{frontmatter}{body}")
    }

    #[test]
    fn described_album_prints_rule_abstracts_and_key() {
        let (output, plan) = project_fixture(described_files(), "eat.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert!(edition.contents);
        // The group field's rule opens Contents, before the list.
        let contents = output.find("::: {.bob-contents}").expect("contents");
        let rule = "[Pick the section the zettel argues]{.bob-contents-rule}";
        let rule_at = output.find(rule).expect("contents rule");
        assert!(
            rule_at > contents,
            "rule prints inside Contents, got:\n{output}"
        );
        let list_at = output[rule_at..].find("- [").expect("contents list");
        assert!(
            list_at > rule.len(),
            "rule prints above the Contents list, got:\n{output}"
        );
        // Each described group carries its abstract right after its link.
        let memory_link = "- [🧠 Memory](<#grp-memory>)";
        assert!(
            output.contains(&format!(
                "{memory_link}\n  [How agents remember]{{.bob-contents-lede}}"
            )),
            "memory abstract follows its Contents link, got:\n{output}"
        );
        assert!(
            !output.contains("[🛠️ Tools](<#grp-tools>)\n  ["),
            "undescribed groups print no abstract, got:\n{output}"
        );
        // The group heading lede uses the styled span.
        assert!(
            output.contains("[How agents remember]{.bob-lede}"),
            "group lede uses the styled span, got:\n{output}"
        );
        // Empty described groups name no Key row: the value never meets a card.
        assert!(
            !output.contains("An empty described group"),
            "empty groups stay out of the Key, got:\n{output}"
        );
        // The Key follows Contents, excludes the group field, and names only
        // used described values in outline pre-order.
        let key_at = output.find("::: {.bob-key}").expect("key");
        assert!(key_at > contents, "key follows Contents, got:\n{output}");
        assert!(
            !output[key_at..].contains("label=\"Section\""),
            "album keys exclude the group field, got:\n{}",
            &output[key_at..]
        );
        let status_at = output[key_at..]
            .find("label=\"Status\"")
            .expect("status key entry");
        let verdict_at = output[key_at..]
            .find("label=\"Verdict\"")
            .expect("verdict key entry with a rule but no described rows");
        assert!(
            status_at < verdict_at,
            "key entries follow schema order, got:\n{}",
            &output[key_at..]
        );
        let key_end = output[key_at..]
            .find("\n::::")
            .map(|index| key_at + index)
            .unwrap_or(output.len());
        let key_text = &output[key_at..key_end];
        assert!(
            key_text.contains("[🌱 Seed]{.chip} A title and a real claim"),
            "used described values print as chip rows, got:\n{key_text}"
        );
        assert!(
            key_text.contains(
                "[[🌱 Seed › ]{.bob-crumb}📝 Draft]{.chip} Prose exists but is not placed"
            ),
            "nested described values carry crumbs, got:\n{key_text}"
        );
        assert!(
            !key_text.contains("Later"),
            "undescribed values print no row, got:\n{key_text}"
        );
    }

    #[test]
    fn key_omits_rule_fields_that_no_printed_card_shows() {
        let mut files = described_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "    verdict:\n      description: \"The verdict on the zettel\"\n",
            concat!(
                "    mood:\n",
                "      description: \"Never shown on a card\"\n",
                "      values:\n",
                "        calm: \"Calm\"\n",
                "    verdict:\n",
                "      description: \"The verdict on the zettel\"\n",
            ),
        );
        let (output, plan) = project_fixture(files, "eat.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert!(
            !edition.key.iter().any(|field| field.label == "Mood"),
            "a rule field with no printed chips stays out of the Key, got: {:?}",
            edition
                .key
                .iter()
                .map(|field| field.label.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            edition.key.iter().any(|field| field.label == "Verdict"),
            "a shown field with a rule and no described rows still gets an entry"
        );
        assert!(
            !output.contains("label=\"Mood\""),
            "Mood must not print in the Key, got:\n{output}"
        );
    }

    #[test]
    fn described_nested_groups_print_abstracts_at_depth() {
        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1
            .replace(
                "    section:\n      required: true\n",
                "    section:\n      required: true\n      description: \"Pick the section\"\n",
            )
            .replace(
                "what: {label: \"🧱 What\"}",
                "what: {label: \"🧱 What\", description: \"What the outline holds\"}",
            )
            .replace(
                "macros: {label: \"📜 Macros\", parent: what}",
                "macros: {label: \"📜 Macros\", parent: what, description: \"How prompts read\"}",
            );
        let (output, _) = project_fixture(files, "eat.md");
        assert!(
            output.contains("[Pick the section]{.bob-contents-rule}"),
            "nested editions print the group rule, got:\n{output}"
        );
        assert!(
            output.contains(
                "- [🧱 What](<#grp-what>)\n  [What the outline holds]{.bob-contents-lede}"
            ),
            "depth-0 abstract follows its link, got:\n{output}"
        );
        assert!(
            output.contains(
                "- [📜 Macros](<#grp-macros>)\n    [How prompts read]{.bob-contents-lede}"
            ),
            "depth-1 abstract follows its link at depth, got:\n{output}"
        );
        let what_heading =
            output.find("# 🧱 What {#grp-what").expect("what heading");
        assert!(
            output[what_heading..]
                .contains("[What the outline holds]{.bob-lede}"),
            "depth-0 lede under its heading, got:\n{output}"
        );
        let macros_heading = output
            .find("## 📜 Macros {#grp-macros")
            .expect("macros heading");
        assert!(
            output[macros_heading..].contains("[How prompts read]{.bob-lede}"),
            "depth-1 lede under its heading, got:\n{output}"
        );
        assert!(
            !output.contains("bob-key"),
            "no described chips and no rules means no Key, got:\n{output}"
        );
    }

    #[test]
    fn record_edition_key_includes_group_value() {
        let (output, plan) = project_fixture(described_files(), "eat/r1.md");
        assert_eq!(plan.source_kind, "record");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert!(!edition.contents);
        let key_at = output.find("::: {.bob-key}").expect("record key");
        let anchor_at = output.find("[]{#rec-r1}").expect("record anchor");
        assert!(
            key_at < anchor_at,
            "record key prints before the record content, got:\n{output}"
        );
        let key_text = &output[key_at..];
        assert!(
            key_text.contains("label=\"Section\""),
            "record keys include the group field, got:\n{key_text}"
        );
        assert!(
            key_text.contains("[🧠 Memory]{.chip} How agents remember"),
            "record key defines the group value, got:\n{key_text}"
        );
        assert!(
            key_text.contains("label=\"Status\"")
                && key_text
                    .contains("[🌱 Seed]{.chip} A title and a real claim"),
            "record key defines printed chips, got:\n{key_text}"
        );
    }

    #[test]
    fn hostile_descriptions_stay_inert() {
        let mut files = described_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "How agents remember",
            "Weird *stars* [[here]] #tag | pipe <b> 100% $5 {x} \\\\ end",
        );
        let (output, _) = project_fixture(files, "eat.md");
        assert!(
            output.contains(
                "[Weird \\*stars\\* \\[\\[here\\]\\] \\#tag \\| pipe \\<b\\> 100\\% \\$5 \\{x\\} \\\\ end]{.bob-lede}"
            ),
            "hostile text escapes inside the lede span, got:\n{output}"
        );
        assert!(
            !output.contains("*stars*"),
            "no raw emphasis survives, got:\n{output}"
        );
    }

    #[test]
    fn stale_callout_projection_golden_uses_folder_membership() {
        let mut files = synthetic_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1.push_str(
            "\n## Records\n> [!records] 1 zettel\n> - [[eat/r1|Long Claim]]\n",
        );
        let (output, plan) = project_fixture(files, "eat.md");
        assert_eq!(plan.album.record_anchor_ids.len(), 6);
        assert!(output.contains("Compact Row"));
        assert_golden(&output, "album-stale-callout");
    }

    #[test]
    fn record_edition_projection_golden() {
        let (output, plan) = project_fixture(synthetic_files(), "eat/r1.md");
        assert_eq!(plan.source_kind, "record");
        assert_eq!(plan.album.kind, EditionKind::Record);
        assert_eq!(plan.album.record_anchor_ids.len(), 1);
        assert!(output.contains("bob-kind: record"));
        assert!(output.contains("[]{#rec-r1}"));
        assert!(!output.contains(".bob-record}"));
        assert_golden(&output, "record-edition");
    }

    fn masthead_omitted_text(plan: &AlbumProjectionPlan) -> Option<String> {
        plan.projection
            .view
            .masthead
            .omitted
            .as_ref()
            .map(|inlines| {
                inlines
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("")
            })
    }

    #[test]
    fn record_edition_masthead_carries_the_restorable_segment() {
        let (output, plan) = project_fixture(synthetic_files(), "eat/r3.md");
        assert_eq!(plan.album.kind, EditionKind::Record);
        assert_eq!(
            masthead_omitted_text(&plan).as_deref(),
            Some("1 legacy Source sections (-C restores)"),
        );
        assert!(
            output.contains("bob-omitted:")
                && output.contains("legacy Source sections"),
            "record output keeps the restorable segment, got:\n{output}"
        );
        assert!(
            !output.contains("hidden keys")
                && !output.contains("walk lines removed"),
            "bookkeeping stays out of the masthead, got:\n{output}"
        );
    }

    #[test]
    fn track_edition_masthead_carries_the_restorable_segment() {
        let mut files = nested_files();
        let r1 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r1.md")
            .expect("r1");
        r1.1.push_str("\n## Source\n\n```text\nlegacy source dump\n```\n");
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        let (output, plan) =
            project_fixture(files, "eat/tracks/section/what.md");
        assert_eq!(plan.album.kind, EditionKind::Track);
        assert_eq!(
            masthead_omitted_text(&plan).as_deref(),
            Some("1 legacy Source sections (-C restores)"),
        );
        assert!(
            output.contains("bob-omitted:")
                && output.contains("legacy Source sections"),
            "track output keeps the restorable segment, got:\n{output}"
        );
        assert!(
            !output.contains("hidden keys")
                && !output.contains("walk lines removed"),
            "bookkeeping stays out of the masthead, got:\n{output}"
        );
    }

    #[test]
    fn album_masthead_sums_only_printed_records() {
        let files = synthetic_files();
        let (_, full) = project_fixture(files.clone(), "eat.md");
        assert_eq!(
            masthead_omitted_text(&full).as_deref(),
            Some("1 legacy Source sections (-C restores)"),
        );
        let section = "Memory".to_string();
        let (_, narrowed) =
            project_fixture_with_sections(files, "eat.md", &[section]);
        assert_eq!(
            masthead_omitted_text(&narrowed).as_deref(),
            None,
            "-S Memory prints no legacy-dump record, so the masthead is empty"
        );
    }

    fn with_hidden_notes(
        mut files: Vec<(String, String)>,
    ) -> Vec<(String, String)> {
        for (path, text) in &mut files {
            match path.as_str() {
                "eat/r1.md" => text.push_str(concat!(
                    "\n## Notes\n\n",
                    "- Visible keep\n",
                    "- Rec parent #hide\n",
                    "  - Why: because\n",
                    "  - Where: here\n",
                    "  - Fix: do it\n",
                )),
                "eat/r3.md" => {
                    *text = text.replace(
                        "## Source",
                        concat!(
                            "- secret recipe #hide\n",
                            "\n  ```rust\n",
                            "  fn hidden_code() {}\n",
                            "  ```\n",
                            "- leftover secret #hide\n\n",
                            "## Source",
                        ),
                    );
                }
                "eat/r5.md" => {
                    text.push_str("\n## Notes\n\n- only secret #hide\n")
                }
                _ => {}
            }
        }
        files
    }

    fn meta_text(plan: &AlbumProjectionPlan, stem: &str) -> String {
        plan.projection
            .view
            .edition
            .as_ref()
            .expect("edition")
            .records
            .iter()
            .find(|record| record.route.ends_with(stem))
            .map(|record| {
                record
                    .meta
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>()
            })
            .unwrap_or_default()
    }

    fn record_is_row(plan: &AlbumProjectionPlan, stem: &str) -> bool {
        plan.projection
            .view
            .edition
            .as_ref()
            .expect("edition")
            .records
            .iter()
            .find(|record| record.route.ends_with(stem))
            .map(|record| record.row)
            .expect("record")
    }

    #[test]
    fn fixtures_without_hide_match_show_hidden_byte_for_byte() {
        let files = synthetic_files();
        let (default_output, default_plan) =
            project_fixture(files.clone(), "eat.md");
        let (shown_output, shown_plan) =
            project_fixture_show_hidden(files, "eat.md");
        assert_eq!(default_output, shown_output);
        assert_eq!(default_plan.album.hidden_notes, 0);
        assert_eq!(shown_plan.album.hidden_notes, 0);
    }

    #[test]
    fn album_hides_notes_and_show_hidden_restores_the_source() {
        let files = with_hidden_notes(synthetic_files());
        let (hidden, hidden_plan) = project_fixture(files.clone(), "eat.md");
        let (shown, shown_plan) =
            project_fixture_show_hidden(files.clone(), "eat.md");
        assert_eq!(hidden_plan.album.hidden_notes, 4);
        assert_eq!(shown_plan.album.hidden_notes, 4);
        assert_eq!(
            masthead_omitted_text(&hidden_plan).as_deref(),
            Some(
                "4 hidden notes (-U restores) · 1 legacy Source sections (-C restores)"
            ),
        );
        assert_eq!(
            masthead_omitted_text(&shown_plan).as_deref(),
            Some("1 legacy Source sections (-C restores)"),
        );
        assert!(
            !hidden.contains("Rec parent")
                && !hidden.contains("secret recipe")
                && !hidden.contains("leftover secret")
                && !hidden.contains("only secret")
                && !hidden.contains("fn hidden_code"),
            "default edition drops hidden notes, got:\n{hidden}"
        );
        assert!(
            hidden.contains("Visible keep") && hidden.contains("fn sample"),
            "visible notes and unhidden code stay, got:\n{hidden}"
        );
        assert!(
            shown.contains("Rec parent")
                && shown.contains("secret recipe")
                && shown.contains("leftover secret")
                && shown.contains("only secret")
                && shown.contains("fn hidden_code"),
            "-U restores hidden notes, got:\n{shown}"
        );
        assert!(
            meta_text(&hidden_plan, "r1").contains("1 hidden note"),
            "singular card meta, got:\n{}",
            meta_text(&hidden_plan, "r1")
        );
        assert!(
            meta_text(&hidden_plan, "r3").contains("2 hidden notes"),
            "plural card meta, got:\n{}",
            meta_text(&hidden_plan, "r3")
        );
        assert!(
            meta_text(&hidden_plan, "r5").contains("1 hidden note"),
            "all-hidden card keeps the count, got:\n{}",
            meta_text(&hidden_plan, "r5")
        );
        assert!(
            !meta_text(&shown_plan, "r1").contains("hidden note")
                && !meta_text(&shown_plan, "r3").contains("hidden note")
                && !meta_text(&shown_plan, "r5").contains("hidden note"),
            "-U leaves card meta unmarked, got r1={:?} r3={:?} r5={:?}",
            meta_text(&shown_plan, "r1"),
            meta_text(&shown_plan, "r3"),
            meta_text(&shown_plan, "r5"),
        );
        assert!(
            record_is_row(&hidden_plan, "r5"),
            "an all-hidden record compact to a row"
        );
        assert!(
            !record_is_row(&shown_plan, "r5"),
            "-U keeps an all-hidden record full when its notes print"
        );
        assert_golden(&shown, "album-hidden-shown");
        assert_golden(&hidden, "album-hidden");
    }

    #[test]
    fn record_and_track_editions_print_hidden_note_mastheads() {
        let files = with_hidden_notes(synthetic_files());
        let (record_hidden, record_plan) =
            project_fixture(files.clone(), "eat/r1.md");
        let (record_shown, _) =
            project_fixture_show_hidden(files.clone(), "eat/r1.md");
        assert_eq!(record_plan.album.kind, EditionKind::Record);
        assert_eq!(record_plan.album.hidden_notes, 1);
        assert_eq!(
            masthead_omitted_text(&record_plan).as_deref(),
            Some("1 hidden note (-U restores)"),
        );
        assert!(!record_hidden.contains("Rec parent"));
        assert!(record_shown.contains("Rec parent"));
        assert_golden(&record_shown, "record-hidden-shown");

        let mut track_files = with_hidden_notes(nested_files());
        track_files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        let (track_hidden, track_plan) =
            project_fixture(track_files.clone(), "eat/tracks/section/what.md");
        let (track_shown, _) = project_fixture_show_hidden(
            track_files,
            "eat/tracks/section/what.md",
        );
        assert_eq!(track_plan.album.kind, EditionKind::Track);
        assert!(
            track_plan.album.hidden_notes >= 1,
            "track sums printed hidden notes, got {}",
            track_plan.album.hidden_notes
        );
        assert!(
            masthead_omitted_text(&track_plan)
                .as_deref()
                .is_some_and(|text| text.contains("hidden note")),
            "track masthead names hidden notes, got {:?}",
            masthead_omitted_text(&track_plan)
        );
        assert!(!track_hidden.contains("Rec parent"));
        assert!(track_shown.contains("Rec parent"));
        assert_golden(&track_shown, "track-hidden-shown");
    }

    #[test]
    fn section_filter_counts_only_printed_hidden_notes() {
        let files = with_hidden_notes(synthetic_files());
        let (_, full) = project_fixture(files.clone(), "eat.md");
        assert_eq!(full.album.hidden_notes, 4);
        let memory = "Memory".to_string();
        let (_, narrowed) =
            project_fixture_with_sections(files, "eat.md", &[memory]);
        assert_eq!(
            narrowed.album.hidden_notes, 1,
            "-S Memory prints only r1's hidden note"
        );
        assert_eq!(
            masthead_omitted_text(&narrowed).as_deref(),
            Some("1 hidden note (-U restores)"),
        );
    }

    #[test]
    fn index_by_projection_golden_has_subgroups_and_missing_label() {
        let mut files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                album_file().replace(
                    "index_group_by: section",
                    "index_group_by: section\nindex_by: district",
                ),
            ),
        ];
        for index in 0..13 {
            let district = if index == 12 {
                String::new()
            } else if index < 7 {
                "district: downtown\n".to_string()
            } else {
                "district: uptown\n".to_string()
            };
            let mut note = record(
                &format!("Place {index:02}"),
                "memory",
                Some("seed"),
                "",
                "",
            );
            note = note.replace(
                "status: seed\n",
                &format!("status: seed\n{district}"),
            );
            files.push((format!("eat/r{index:02}.md"), note));
        }
        let (output, _) = project_fixture(files, "eat.md");
        assert!(output.contains(".bob-subgroup"));
        assert!(output.contains("No District"));
        assert_golden(&output, "album-index-by");
    }

    #[test]
    fn record_meta_never_links_to_own_anchor() {
        let (_, plan) = project_fixture(synthetic_files(), "eat.md");
        let view = &plan.projection.view;
        let edition = view.edition.as_ref().expect("album edition");
        assert!(!edition.records.is_empty(), "synthetic has records");
        for record in &edition.records {
            assert!(
                !record.meta.is_empty(),
                "record {} has meta",
                record.route
            );
            // Every album record's meta must end with an obsidian:// ↗.
            let last_link = record.meta.iter().rev().find_map(|inline| {
                if let Inline::Link { target, .. } = inline {
                    Some(target)
                } else {
                    None
                }
            });
            match last_link {
                Some(ViewLinkTarget::ObsidianUri(uri)) => {
                    assert!(
                        uri.contains("obsidian://"),
                        "record {} arrow is Obsidian: {uri}",
                        record.route
                    );
                }
                other => panic!(
                    "record {} meta does not end with an Obsidian arrow: {other:?}",
                    record.route
                ),
            }
            // No meta link may point at the record's own anchor: an internal
            // target whose source route is the record itself. Record anchors
            // share the same fragment ("edition-record") across records, so
            // the source route is the self-link signal, not the fragment.
            for inline in &record.meta {
                if let Inline::Link {
                    target: ViewLinkTarget::Internal(identity),
                    ..
                } = inline
                {
                    assert_ne!(
                        identity.source.route.to_lowercase(),
                        record.route.to_lowercase(),
                        "record {} meta internal link targets itself",
                        record.route
                    );
                }
            }
        }
    }

    #[test]
    fn metatext_projects_wikilinks_with_labels_and_uris() {
        let (output, plan) = project_fixture(synthetic_files(), "eat.md");
        let view = &plan.projection.view;
        let edition = view.edition.as_ref().expect("album edition");
        let r1 = edition
            .records
            .iter()
            .find(|record| record.route == "eat/r1")
            .expect("r1 record");
        // District MetaText holds an aliased block-fragment wikilink plus a
        // same-album wikilink. Both must read as links, not raw syntax.
        let mut labels = Vec::new();
        let mut uris = Vec::new();
        let mut internals = 0usize;
        for inline in &r1.meta {
            match inline {
                Inline::Text(text) => {
                    assert!(
                        !text.contains("[[") && !text.contains("]]"),
                        "field value prints no raw wikilinks: {text:?}"
                    );
                    // Block-ID carets never leak outside code.
                    if text.contains('^') {
                        panic!(
                            "field value prints a bare block-id caret: {text:?}"
                        );
                    }
                }
                Inline::Link { label, target } => {
                    let text = inline_text(label);
                    labels.push(text.clone());
                    match target {
                        ViewLinkTarget::ObsidianUri(uri) => {
                            uris.push(uri.clone());
                        }
                        ViewLinkTarget::Internal(_) => {
                            internals += 1;
                        }
                        _ => {}
                    }
                }
                Inline::Chip(chip) => {
                    for inner in &chip.content {
                        if let Inline::Text(text) = inner {
                            assert!(
                                !text.contains("[["),
                                "chip prints no raw wikilinks"
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(
            labels.iter().any(|label| label.contains("cranford")),
            "aliased block-fragment label reads as phrase: {labels:?}"
        );
        assert!(
            uris.iter().any(|uri| uri.contains("z-241117-0b")),
            "block fragment kept in Obsidian URI: {uris:?}"
        );
        assert!(
            internals >= 1,
            "same-album wikilink becomes an internal jump: {labels:?}"
        );
        // Projected body must also carry no raw wikilink or block-ID residue
        // outside code.
        assert!(
            !output.contains("[[Area"),
            "projected body has no raw wikilink: {output}"
        );
        assert!(
            !output.contains("[[eat/r2]]"),
            "same-album wikilink projected: {output}"
        );
    }

    #[test]
    fn nested_depth_three_projection_golden() {
        let (output, plan) = project_fixture(nested_files(), "eat.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let what = edition
            .groups
            .iter()
            .find(|group| group.value == "what")
            .expect("what chapter");
        assert_eq!(what.depth, 0);
        assert_eq!(what.count, 5);
        assert_eq!(what.children.len(), 1);
        assert_eq!(what.children[0].value, "macros");
        assert_eq!(what.children[0].depth, 1);
        assert_eq!(what.children[0].count, 2);
        assert_eq!(what.children[0].children[0].value, "inner");
        assert_eq!(what.children[0].children[0].depth, 2);
        assert_eq!(what.children[0].children[0].count, 1);
        let extra = edition
            .groups
            .iter()
            .find(|group| group.value == "extra")
            .expect("all-in-subsections parent");
        assert!(extra.records.is_empty(), "extra has no own records");
        assert_eq!(extra.count, 1);
        assert_eq!(extra.children[0].value, "extra_child");
        assert!(output.contains("depth=\"0\""));
        assert!(output.contains("depth=\"1\""));
        assert!(output.contains("depth=\"2\""));
        assert!(output.contains("kicker=\"Section 1 of 2 · 5 zettels\""));
        assert!(output.contains("kicker=\"🧱 What › 1 of 1 · 2 zettels\""));
        assert!(output
            .contains("kicker=\"🧱 What › 📜 Macros › 1 of 1 · 1 zettels\""));
        assert!(output.contains("[[🌱 Seed › ]{.bob-crumb}📝 Draft]{.chip}"));
        assert!(
            output.contains("🎨 Art"),
            "empty Art group is listed, got:\n{output}"
        );
        let what_heading =
            output.find("# 🧱 What {#grp-what").expect("what heading");
        let macros_heading = output
            .find("## 📜 Macros {#grp-macros")
            .expect("macros heading");
        let row_heading = output.find("## What Row {#rec-r2").expect("row");
        assert!(
            what_heading < row_heading && row_heading < macros_heading,
            "row-density record sits directly before the nested opener"
        );
        assert_golden(&output, "album-nested");
    }

    #[test]
    fn nested_section_filter_keeps_subtree_and_ancestor_context() {
        let (parent, plan) = project_fixture_with_sections(
            nested_files(),
            "eat.md",
            &["what".to_string()],
        );
        assert_eq!(plan.album.shown_members, 5);
        assert!(parent.contains("Showing 5 of 6 zettels"));
        assert!(parent.contains("# 🧱 What {#grp-what"));
        assert!(parent.contains("## 📜 Macros {#grp-macros"));
        assert!(parent.contains("### 🧩 Inner {#grp-inner"));
        assert!(!parent.contains("# ✨ Extra"));

        let (leaf, leaf_plan) = project_fixture_with_sections(
            nested_files(),
            "eat.md",
            &["inner".to_string()],
        );
        assert_eq!(leaf_plan.album.shown_members, 1);
        assert!(leaf.contains("# 🧱 What {#grp-what"));
        assert!(leaf.contains("## 📜 Macros {#grp-macros"));
        assert!(leaf.contains("### 🧩 Inner {#grp-inner"));
        assert!(leaf.contains("#### Inner Card {#rec-r4"));
        assert!(!leaf.contains("What Full"));
        assert!(!leaf.contains("Macros Card"));
        let what = leaf_plan
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .find(|group| group.value == "what")
            .expect("ancestor context");
        assert!(
            what.records.is_empty(),
            "unselected ancestor keeps no own records"
        );
        assert_eq!(what.count, 1);

        let (union, union_plan) = project_fixture_with_sections(
            nested_files(),
            "eat.md",
            &["what".to_string(), "extra".to_string()],
        );
        assert_eq!(union_plan.album.shown_members, 6);
        assert!(union.contains("# ✨ Extra"));
        assert!(union.contains("📦 Box"));
    }

    #[test]
    fn nested_unknown_section_lists_outline_order() {
        let temp = tempfile::tempdir().expect("vault fixture");
        for (relative, text) in nested_files() {
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().expect("parent"))
                .expect("make parent");
            fs::write(path, text).expect("write fixture");
        }
        let root = temp.path().canonicalize().expect("canonical root");
        let mut store = SourceStore::open(&root).expect("open source store");
        let display_path = root.join("eat.md").to_string_lossy().into_owned();
        let note = match classify_target(&mut store, &display_path)
            .expect("classify target")
        {
            SnapshotTarget::VaultNote(note) => note,
            other => panic!("expected vault note, got {other:?}"),
        };
        let mut attachments = AttachmentIndex::new(root.clone());
        let settings = SnapshotSettings::read(&root);
        let syntax = project_obsidian_syntax(
            &mut store,
            &mut attachments,
            &note.identity,
            &settings,
        )
        .expect("project root syntax");
        let title = super::super::plan::select_title(&syntax, "eat", None);
        let error = project_album_snapshot(
            &mut store,
            &note,
            &settings,
            DATE,
            None,
            false,
            false,
            &["Nope".to_string()],
            &syntax,
            title,
        )
        .expect_err("unknown group")
        .to_string();
        assert!(
            error.contains("available groups: 🧱 What · 📜 Macros · 🧩 Inner · ✨ Extra · 📦 Box"),
            "outline pre-order available groups, got: {error}"
        );
    }

    #[test]
    fn parent_track_prints_own_records_then_nested_source_sections() {
        let mut files = nested_files();
        files.push((
            "eat/r7.md".to_string(),
            record("What Last", "what", Some("seed"), "", ""),
        ));
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stale stored summary."),
        ));

        let (output, plan) =
            project_fixture(files, "eat/tracks/section/what.md");
        assert_eq!(plan.source_kind, "track");
        assert_eq!(plan.album.kind, EditionKind::Track);
        assert_eq!(plan.dated_stem, "eat_section_what_261203");
        assert_eq!(
            plan.identity_title,
            "Nested Album · Section · 🧱 What · 2026-12-03"
        );
        assert!(output.contains("bob-kind: track"));
        assert!(!output.contains("Stale stored summary"));
        assert!(output.contains("TRACK · NESTED ALBUM · SECTION"));
        assert!(output.contains("# 📜 Macros {#grp-macros"));
        assert!(output.contains("## Macros Card {#rec-r3"));
        assert!(output.contains("## 🧩 Inner {#grp-inner"));
        assert!(output.contains("### Inner Card {#rec-r4"));
        let contents_at =
            output.find("::: {.bob-contents}").expect("Contents block");
        assert!(contents_at < output.find("What Full").unwrap());
        assert!(
            output.find("What Full").unwrap()
                < output.find("Macros Card").unwrap()
        );
        assert!(
            output.find("What Row").unwrap()
                < output.find("Macros Card").unwrap()
        );
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert_eq!(edition.root_records.len(), 4);
        assert_eq!(edition.groups[0].count, 2);
        assert_eq!(edition.groups[0].children[0].count, 1);
    }

    #[test]
    fn track_edition_record_order_matches_stored_page() {
        let mut files = nested_files();
        let r1 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r1.md")
            .expect("r1");
        r1.1 = concat!(
            "---\n",
            "status: seed\n",
            "title: \"What Full\"\n",
            "parent: [[eat]]\n",
            "type: [[record]]\n",
            "section: what\n",
            "claim: What full claim is long enough to count as featured prose for the nested print fixture.\n",
            "---\n",
        )
        .to_string();
        let r6 = files
            .iter_mut()
            .find(|(path, _)| path == "eat/r6.md")
            .expect("r6");
        r6.1 = concat!(
            "---\n",
            "claim:\n",
            "status: seed\n",
            "section: what\n",
            "parent: [[eat]]\n",
            "title: \"What Extra\"\n",
            "type: [[record]]\n",
            "---\n",
        )
        .to_string();
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/macros/inner.md".to_string(),
            track_page("section", "inner", "Stored summary."),
        ));

        let parent_stored = rendered_track_page(&files, "section", "what");
        let leaf_stored = rendered_track_page(&files, "section", "inner");
        let (_, parent_plan) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        let (_, leaf_plan) =
            project_fixture(files, "eat/tracks/section/what/macros/inner.md");
        assert_eq!(
            stored_page_record_stems(&parent_stored, "eat"),
            edition_record_stems(&parent_plan),
            "parent track stored page vs edition order\nstored:\n{parent_stored}"
        );
        assert_eq!(
            stored_page_record_stems(&leaf_stored, "eat"),
            edition_record_stems(&leaf_plan),
            "leaf track stored page vs edition order\nstored:\n{leaf_stored}"
        );
        let parent_stems = edition_record_stems(&parent_plan);
        assert!(
            parent_stems.len() > 1,
            "parent track has its own records and nested members: {parent_stems:?}"
        );
        let titles: Vec<_> = parent_plan
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .records
            .iter()
            .map(|record| record.title.as_str())
            .collect();
        let mut sorted = titles.clone();
        sorted.sort();
        assert_ne!(
            titles, sorted,
            "the compared sequence is not global title order: {titles:?}"
        );
    }

    #[test]
    fn track_section_filter_and_leaf_refusal_follow_subtrack_tree() {
        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "macros: {label: \"📜 Macros\", parent: what}",
            concat!(
                "macros: {label: \"📜 Macros\", parent: what}\n",
                "        prompt: {label: \"Prompt\", parent: what}",
            ),
        );
        files.push((
            "eat/r8.md".to_string(),
            record("Prompt Card", "prompt", Some("seed"), "", ""),
        ));
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/macros/inner.md".to_string(),
            track_page("section", "inner", "Stored summary."),
        ));
        let (_, unfiltered) = try_project_fixture_with_sections(
            files.clone(),
            "eat/tracks/section/what.md",
            &[],
        )
        .expect("unfiltered parent track");
        assert_eq!(unfiltered.album.track_sections, 3);
        let (output, plan) = try_project_fixture_with_sections(
            files.clone(),
            "eat/tracks/section/what.md",
            &["macros".to_string()],
        )
        .expect("parent subtrack selection");
        assert_eq!(plan.album.shown_members, 2);
        assert_eq!(plan.album.track_sections, 2);
        assert!(output.contains("Showing 2 of 6 zettels"));
        assert!(output.contains("Macros Card"));
        assert!(output.contains("Inner Card"));
        assert!(!output.contains("What Full"));
        assert!(!output.contains("Prompt Card"));

        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/what/macros/inner.md",
            &["anything".to_string()],
        )
        .expect_err("leaf tracks have no sections");
        assert!(error.contains("a leaf track has no sections"), "{error}");
    }

    #[test]
    fn track_validation_teaches_for_untracked_and_unknown_values() {
        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album.1.replace(
            "type: [[album]]\n",
            "type: [[album]]\ntracks: [status]\n",
        );
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/what.md",
            &[],
        )
        .expect_err("untracked fields refuse");
        assert!(
            error.contains(
                "track edition unavailable: field section has no tracks"
            ),
            "{error}"
        );

        let mut files = nested_files();
        files.push((
            "eat/tracks/section/unknown.md".to_string(),
            track_page("section", "unknown", "Stored summary."),
        ));
        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/unknown.md",
            &[],
        )
        .expect_err("unknown choices refuse");
        assert!(
            error.contains("unknown is not a choice of section"),
            "{error}"
        );

        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album
            .1
            .replace(
                "type: [[album]]\n",
                "type: [[album]]\ntracks: [section]\n",
            )
            .replace(
                "what: {label: \"🧱 What\"}",
                "what: {label: \"🧱 What\", parent: macros}",
            );
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/what.md",
            &[],
        )
        .expect_err("held outline refuses track projection");
        assert!(error.contains("section's outline is held"), "{error}");

        let mut files = nested_files();
        files.push((
            "eat/tracks/section/what/inner.md".to_string(),
            track_page("section", "macros", "Stored summary."),
        ));
        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/what/inner.md",
            &[],
        )
        .expect_err("noncanonical track path refuses projection");
        assert!(
            error.contains("is not the canonical page for macros"),
            "{error}"
        );
    }

    #[test]
    fn track_status_cards_keep_group_choice_chips_and_crumbs() {
        let mut files = nested_files();
        let album = files
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album fixture");
        album.1 = album
            .1
            .replace(
                "seed: {label: \"🌱 Seed\"}",
                "seed: {label: \"🌱 Seed\", description: \"A described track choice.\"}",
            )
            .replace(
                "what: {label: \"🧱 What\"}",
                "what: {label: \"🧱 What\", description: \"A described group.\"}",
            );
        files.push((
            "eat/tracks/status/seed.md".to_string(),
            track_page("status", "seed", "Stored summary."),
        ));
        let (output, plan) =
            project_fixture(files, "eat/tracks/status/seed.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert_eq!(edition.kind, EditionKind::Track);
        assert!(output.contains("bob-kind: track"));
        assert!(output.contains(".bob-crumb"));
        assert!(output.contains("📜 Macros"));
        assert!(plan.projection.view.masthead.dek.as_deref().is_some_and(
            |dek| inline_text(dek).contains("A described track choice.")
        ));
        assert!(edition.key.iter().flat_map(|field| &field.rows).any(|row| {
            row.value == "what" && row.description == "A described group."
        }));
        let inner = edition
            .records
            .iter()
            .find(|record| record.route == "eat/r4")
            .expect("inner record in status track");
        assert!(!inline_text(&inner.meta).contains("Seed"));
        assert!(inline_text(&inner.meta).contains("Inner"));
    }

    #[test]
    fn record_edition_kicker_includes_group_path() {
        let (output, _) = project_fixture(synthetic_files(), "eat/r1.md");
        assert!(output
            .contains("bob-kicker: RECORD · 📇 SYNTHETIC ALBUM · 🧠 MEMORY"));
    }

    #[test]
    fn ungrouped_album_projection_golden() {
        let files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    status:\n      values:\n        seed: \"🌱 Seed\"\n---\n# Ungrouped Album\n\nIntro.\n"
                    .to_string(),
            ),
            (
                "eat/r1.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"One\"\nparent: [[eat]]\nstatus: seed\n---\n"
                    .to_string(),
            ),
            (
                "eat/r2.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Two\"\nparent: [[eat]]\nstatus: seed\n---\n"
                    .to_string(),
            ),
        ];
        let (output, plan) = project_fixture(files, "eat.md");
        assert!(!plan.projection.view.edition.as_ref().unwrap().grouped);
        assert!(!output.contains(".bob-group"));
        assert!(output.contains("## One {#rec-r1 .bob-record"));
        assert_golden(&output, "album-ungrouped");
    }

    #[test]
    fn numbered_parent_track_matches_stored_tokens_and_omits_kicker_ordinals() {
        let files = numbered_nested_files();
        let (output, plan) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        let edition = plan.projection.view.edition.as_ref().unwrap();
        assert_eq!(edition.kind, EditionKind::Track);
        assert_edition_matches_stored_tokens(&files, "section", "what", &plan);
        let own = edition
            .records
            .iter()
            .find(|record| record.route == "eat/r1")
            .expect("own record");
        assert_eq!(own.section_number.as_deref(), Some("2."));
        assert_eq!(own.title, "What Full");
        let intro = edition
            .records
            .iter()
            .find(|record| record.route == "eat/r6")
            .expect("token-shaped own record");
        assert_eq!(intro.section_number.as_deref(), Some("1."));
        assert_eq!(intro.title, "1. Introduction");
        let macros = edition
            .groups
            .iter()
            .find(|group| group.value == "macros")
            .expect("macros");
        assert_eq!(macros.section_number.as_deref(), Some("5."));
        assert_eq!(macros.kicker, "2 zettels");
        let inner = macros
            .children
            .iter()
            .find(|group| group.value == "inner")
            .expect("inner");
        assert_eq!(inner.section_number.as_deref(), Some("5.2"));
        assert_eq!(inner.kicker, "📜 Macros › 1 zettels");
        let tools = edition
            .groups
            .iter()
            .find(|group| group.value == "tools")
            .expect("tools after empty gap and empty extra");
        assert_eq!(tools.section_number.as_deref(), Some("7."));
        assert!(!output.contains("kicker=\"Section "), "{output}");
        assert!(!output.contains(" › 1 of "), "{output}");
        assert!(!output.contains("grp-gap"), "{output}");
        assert!(!output.contains("grp-extra"), "{output}");
        assert!(output.contains("[Notes]{.bob-micro"));
        assert!(output.contains("[1\\. Setup]{.bob-micro"));
        assert!(output.contains("# 5\\. 📜 Macros {#grp-macros"));
        assert!(output.contains("## 7\\.1 1\\. Introduction {#rec-r5"));
        assert!(!output.contains("7\\.1 1\\\\. Introduction"), "{output}");
        assert!(output.contains("## 2\\. What Full {#rec-r1 .bob-record"));
        assert!(output.contains("## 1\\. 1\\. Introduction {#rec-r6"));
        assert!(output.contains("<#rec-r5>"));
        assert!(output.contains("<#grp-macros>"));
    }

    #[test]
    fn numbered_leaf_editions_restart_and_number_every_density() {
        let files = numbered_nested_files();
        let (parent_output, parent) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        let (macros_output, macros) =
            project_fixture(files.clone(), "eat/tracks/section/what/macros.md");
        let (inner_output, inner) = project_fixture(
            files.clone(),
            "eat/tracks/section/what/macros/inner.md",
        );
        let (art_output, _art) =
            project_fixture(files.clone(), "eat/tracks/section/art.md");
        assert_edition_matches_stored_tokens(
            &files, "section", "macros", &macros,
        );
        assert_edition_matches_stored_tokens(
            &files, "section", "inner", &inner,
        );
        let parent_macros = parent
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .find(|group| group.value == "macros")
            .expect("parent macros");
        let macros_edition = macros.projection.view.edition.as_ref().unwrap();
        let inner_edition = inner.projection.view.edition.as_ref().unwrap();
        assert_eq!(parent_macros.section_number.as_deref(), Some("5."));
        assert_eq!(
            macros_edition.groups[0].section_number.as_deref(),
            Some("2.")
        );
        let inner_record = inner_edition
            .records
            .iter()
            .find(|record| record.route == "eat/r4")
            .expect("inner leaf record");
        assert_eq!(inner_record.section_number.as_deref(), Some("1."));
        assert!(inner_output.contains("## 1\\. Inner Card {#rec-r4"));
        assert!(!art_output.contains(".bob-group"), "{art_output}");
        assert!(!art_output.contains(".bob-record"), "{art_output}");
        assert!(
            parent_output.contains("## 2\\. What Full"),
            "{parent_output}"
        );
        assert!(macros_output.contains("# 2\\. 🧩 Inner {#grp-inner"));

        let list_files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    tags:\n      list: true\n      numbered: true\n      values:\n        rust: Rust\n        cli: CLI\n    status:\n      values:\n        seed: Seed\n    claim: {}\n---\n# List Album\n".to_string(),
            ),
            (
                "eat/r1.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Full\"\nparent: [[eat]]\ntags: [rust]\nclaim: Rust full claim is long enough to count as featured prose for the numbered list leaf fixture.\n---\n".to_string(),
            ),
            (
                "eat/r2.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Row\"\nparent: [[eat]]\ntags: [rust]\nstatus: seed\n---\n".to_string(),
            ),
            (
                "eat/r3.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Rust Bare\"\nparent: [[eat]]\ntags: [rust]\n---\n".to_string(),
            ),
            (
                "eat/r4.md".to_string(),
                "---\ntype: [[record]]\ntitle: \"Shared\"\nparent: [[eat]]\ntags: [rust, cli]\n---\n".to_string(),
            ),
            (
                "eat/tracks/tags/rust.md".to_string(),
                track_page("tags", "rust", "Stored summary."),
            ),
            (
                "eat/tracks/tags/cli.md".to_string(),
                track_page("tags", "cli", "Stored summary."),
            ),
        ];
        let (rust_output, rust_plan) =
            project_fixture(list_files.clone(), "eat/tracks/tags/rust.md");
        let (_, cli_plan) =
            project_fixture(list_files.clone(), "eat/tracks/tags/cli.md");
        assert_edition_matches_stored_tokens(
            &list_files,
            "tags",
            "rust",
            &rust_plan,
        );
        let rust_edition = rust_plan.projection.view.edition.as_ref().unwrap();
        let rust_tokens: Vec<_> = rust_edition
            .records
            .iter()
            .map(|record| {
                (
                    record.route.as_str(),
                    record.section_number.as_deref(),
                    record.row,
                )
            })
            .collect();
        assert!(
            rust_tokens.iter().all(|(_, token, _)| token.is_some()),
            "list leaf numbers every density: {rust_tokens:?}"
        );
        assert!(
            rust_tokens.iter().any(|(_, _, row)| !*row),
            "{rust_tokens:?}"
        );
        assert!(
            rust_tokens.iter().any(|(_, _, row)| *row),
            "{rust_tokens:?}"
        );
        let cli_shared = cli_plan
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .records
            .iter()
            .find(|record| record.route == "eat/r4")
            .expect("shared list member");
        assert_eq!(cli_shared.section_number.as_deref(), Some("1."));
        assert!(rust_output.contains("1\\."), "{rust_output}");
    }

    #[test]
    fn numbered_track_section_filter_keeps_full_page_tokens() {
        let files = numbered_nested_files();
        let (_, unfiltered) = try_project_fixture_with_sections(
            files.clone(),
            "eat/tracks/section/what.md",
            &[],
        )
        .expect("unfiltered numbered parent");
        let (tools_output, tools) = try_project_fixture_with_sections(
            files.clone(),
            "eat/tracks/section/what.md",
            &["tools".to_string()],
        )
        .expect("select later sibling");
        let (inner_output, inner) = try_project_fixture_with_sections(
            files.clone(),
            "eat/tracks/section/what.md",
            &["inner".to_string()],
        )
        .expect("select grandchild");
        let unfiltered_tools = unfiltered
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .find(|group| group.value == "tools")
            .expect("unfiltered tools");
        let filtered_tools = tools
            .projection
            .view
            .edition
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .find(|group| group.value == "tools")
            .expect("filtered tools");
        assert_eq!(
            filtered_tools.section_number,
            unfiltered_tools.section_number
        );
        assert_eq!(filtered_tools.section_number.as_deref(), Some("7."));
        assert!(!tools_output.contains("What Full"), "{tools_output}");
        assert!(
            tools_output.contains("7\\.1 1\\. Introduction"),
            "{tools_output}"
        );
        let inner_edition = inner.projection.view.edition.as_ref().unwrap();
        let macros = inner_edition
            .groups
            .iter()
            .find(|group| group.value == "macros")
            .expect("macros ancestor remains");
        assert_eq!(macros.section_number.as_deref(), Some("5."));
        assert_eq!(macros.children[0].section_number.as_deref(), Some("5.2"));
        let inner_record = inner_edition
            .records
            .iter()
            .find(|record| record.route == "eat/r4")
            .expect("inner record");
        assert_eq!(inner_record.section_number.as_deref(), Some("5.2.1"));
        assert!(
            inner_output.contains("5\\.2\\.1 Inner Card"),
            "{inner_output}"
        );
        assert_eq!(inner_edition.root_records.len(), 0);
        let error = try_project_fixture_with_sections(
            files,
            "eat/tracks/section/what/macros/inner.md",
            &["anything".to_string()],
        )
        .expect_err("leaf tracks have no sections");
        assert!(error.contains("a leaf track has no sections"), "{error}");
    }

    #[test]
    fn numbered_track_h6_cutoff_matches_stored_page() {
        let album = concat!(
            "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      numbered: true\n      values:\n",
            "        a: A\n        b: {label: B, parent: a}\n        c: {label: C, parent: b}\n        d: {label: D, parent: c}\n        e: {label: E, parent: d}\n        f: {label: F, parent: e}\n        g: {label: G, parent: f}\n",
            "---\n# Deep Album\n",
        );
        let files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            ("eat.md".to_string(), album.to_string()),
            (
                "eat/own.md".to_string(),
                record("Own", "a", Some("seed"), "", ""),
            ),
            (
                "eat/deep.md".to_string(),
                record("Deep", "g", Some("seed"), "", ""),
            ),
            (
                "eat/tracks/section/a.md".to_string(),
                track_page("section", "a", "Stored summary."),
            ),
        ];
        let (output, plan) =
            project_fixture(files.clone(), "eat/tracks/section/a.md");
        assert_edition_matches_stored_tokens(&files, "section", "a", &plan);
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let own = edition
            .records
            .iter()
            .find(|record| record.route == "eat/own")
            .expect("lede");
        assert_eq!(own.section_number.as_deref(), Some("1."));
        fn deepest<'a>(groups: &'a [EditionGroup]) -> &'a EditionGroup {
            groups
                .first()
                .and_then(|group| {
                    if group.children.is_empty() {
                        None
                    } else {
                        Some(deepest(&group.children))
                    }
                })
                .unwrap_or(&groups[0])
        }
        let deep_group = deepest(&edition.groups);
        assert_eq!(deep_group.value, "g");
        assert_eq!(deep_group.section_number, None);
        let deep_record = edition
            .records
            .iter()
            .find(|record| record.route == "eat/deep")
            .expect("past-H6 record");
        assert_eq!(deep_record.section_number, None);
        assert!(output.contains("# 2\\. B {#grp-b"));
        assert!(output.contains("Deep {#rec-deep"));
        assert!(!output.contains("1\\. Deep"), "{output}");
    }

    #[test]
    fn numbered_track_titles_print_literally() {
        let titles = [
            ("r1.md", "1. Introduction"),
            ("r2.md", "1.5 million users"),
            ("r3.md", "9"),
            ("r4.md", "30 Burger"),
            ("r5.md", "787 Coffee"),
            ("r6.md", "2024 taxes"),
            ("r7.md", "🧠 Spark"),
            ("r8.md", "Same"),
            ("r9.md", "Same"),
        ];
        let mut files = vec![
            (
                "Area.md".to_string(),
                "---\ntype: [[area]]\n---\n# Food\n".to_string(),
            ),
            (
                "eat.md".to_string(),
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      numbered: true\n      values:\n        only: Only\n---\n# Title Album\n".to_string(),
            ),
            (
                "eat/tracks/section/only.md".to_string(),
                track_page("section", "only", "Stored summary."),
            ),
        ];
        for (name, title) in titles {
            files.push((
                format!("eat/{name}"),
                record(title, "only", Some("seed"), "", ""),
            ));
        }
        let (output, plan) =
            project_fixture(files.clone(), "eat/tracks/section/only.md");
        assert_edition_matches_stored_tokens(&files, "section", "only", &plan);
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let expected_titles: Vec<&str> =
            titles.iter().map(|(_, title)| *title).collect();
        let actual_titles: Vec<&str> = edition
            .records
            .iter()
            .map(|record| record.title.as_str())
            .collect();
        for title in expected_titles {
            assert!(
                actual_titles.contains(&title),
                "raw title {title} stayed on the record: {actual_titles:?}"
            );
        }
        for record in &edition.records {
            assert!(record.section_number.is_some(), "{}", record.title);
            assert!(
                record.anchor.id.starts_with("rec-"),
                "{}",
                record.anchor.id
            );
        }
        assert!(output.contains("1\\. 1\\. Introduction"));
        assert!(!output.contains("1\\. 1\\\\. Introduction"), "{output}");
        assert!(output.contains("1\\.5 million users"));
        assert!(output.contains("30 Burger"));
        assert!(output.contains("787 Coffee"));
        assert!(output.contains("2024 taxes"));
        assert!(output.contains("🧠 Spark"));
        assert_eq!(
            edition
                .records
                .iter()
                .filter(|record| record.title == "Same")
                .count(),
            2
        );
        assert!(output.contains("obsidian://open?vault=VAULT&file=eat%2Fr1.md"));
        assert!(output.contains("<#rec-r1>"));
        assert!(output.contains("<#rec-r8>"));
        assert!(output.contains("<#rec-r9>"));
    }

    #[test]
    fn numbered_track_contents_matches_headings_and_respects_schema_gate() {
        let files = numbered_nested_files();
        let (first, first_plan) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        let (second, _) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        assert_eq!(first, second, "repeated projection is deterministic");
        let edition = first_plan.projection.view.edition.as_ref().unwrap();
        assert!(edition.contents);
        assert!(edition.records.len() >= 6);
        assert!(first.contains("::: {.bob-contents}"));
        assert!(first.contains("[5\\. 📜 Macros](<#grp-macros>)"));
        assert!(first.contains("[7\\.1 1\\. Introduction](<#rec-r5>)"));
        assert!(first.contains("[1\\. 1\\. Introduction](<#rec-r6>)"));
        assert!(first.contains("# 5\\. 📜 Macros {#grp-macros"));
        assert!(first.contains("## 7\\.1 1\\. Introduction {#rec-r5"));
        assert!(first.contains("obsidian://open?vault=VAULT&file=eat%2Fr5.md"));

        let mut off = files.clone();
        let album = off
            .iter_mut()
            .find(|(path, _)| path == "eat.md")
            .expect("album");
        album.1 = album.1.replace("numbered: true\n", "numbered: false\n");
        let stale = off
            .iter_mut()
            .find(|(path, _)| path == "eat/tracks/section/what.md")
            .expect("stored page");
        stale.1 = stale.1.replace("title:", "section_numbers: true\ntitle:");
        let (off_output, off_plan) =
            project_fixture(off, "eat/tracks/section/what.md");
        let off_edition = off_plan.projection.view.edition.as_ref().unwrap();
        assert!(off_edition
            .records
            .iter()
            .all(|record| record.section_number.is_none()));
        assert!(off_edition
            .groups
            .iter()
            .all(|group| group.section_number.is_none()));
        assert!(off_output.contains("kicker=\"Section "), "{off_output}");
        assert!(!off_output.contains("# 5\\. 📜 Macros"), "{off_output}");

        let (album_output, album_plan) =
            project_fixture(files.clone(), "eat.md");
        let album_edition =
            album_plan.projection.view.edition.as_ref().unwrap();
        assert_eq!(album_edition.kind, EditionKind::Album);
        assert!(album_edition
            .groups
            .iter()
            .all(|group| group.section_number.is_none()));
        assert!(album_output.contains("kicker=\"Section "), "{album_output}");
        let (record_output, record_plan) = project_fixture(files, "eat/r5.md");
        let record_edition =
            record_plan.projection.view.edition.as_ref().unwrap();
        assert_eq!(record_edition.kind, EditionKind::Record);
        assert!(record_edition.records[0].section_number.is_none());
        assert!(
            !record_output.contains("4\\.1 1\\. Introduction"),
            "{record_output}"
        );
    }

    /// The story fixture `tests/cli/albums_story.rs` syncs, with or without
    /// its `prose:` block.
    pub(in crate::native::highlights_ref::note_snapshot) fn story_files(
        bound: bool,
    ) -> Vec<(String, String)> {
        fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(dir).expect("fixture folder") {
                let path = entry.expect("fixture entry").path();
                if path.is_dir() {
                    collect(root, &path, out);
                    continue;
                }
                let name = path.strip_prefix(root).unwrap();
                out.push((
                    name.to_string_lossy().replace('\\', "/"),
                    fs::read_to_string(&path).expect("fixture note"),
                ));
            }
        }
        let root = story_dir().join("vault");
        let mut files = Vec::new();
        collect(&root, &root, &mut files);
        files.sort();
        if !bound {
            let album = files
                .iter_mut()
                .find(|(path, _)| path == "z.md")
                .expect("the album");
            let (head, rest) = album.1.split_once("prose:\n").unwrap();
            let (_, tail) = rest.split_once("record:\n").unwrap();
            album.1 = format!("{head}record:\n{tail}");
        }
        files
    }

    fn story_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/albums/story")
    }

    fn assert_story_golden(name: &str, actual: &str) {
        let path = story_dir().join(format!("{name}.golden.md"));
        // `unbound` is what shipped before story order, so it never moves.
        if !name.starts_with("unbound")
            && std::env::var_os("UPDATE_STORY_GOLDENS").is_some()
        {
            fs::write(&path, actual).expect("write golden");
        }
        let expected = fs::read_to_string(&path).expect("golden");
        assert_eq!(actual, expected, "{name}");
    }

    #[test]
    fn an_unbound_album_edition_keeps_its_bytes() {
        let (markdown, _) = project_fixture(story_files(false), "z.md");
        assert_story_golden("unbound-edition", &markdown);
    }

    #[test]
    fn a_bound_album_edition_follows_the_story() {
        let (markdown, _) = project_fixture(story_files(true), "z.md");
        assert_story_golden("bound-edition", &markdown);
    }

    /// The booklet for one section, as `bob ref create z -S what` prints it.
    #[test]
    fn a_bound_section_prints_its_beats_in_order() {
        let (_, plan) = project_fixture_with_sections(
            story_files(true),
            "z.md",
            &["what".to_owned()],
        );
        assert_eq!(
            edition_record_stems(&plan),
            [
                "meta",
                "retry",
                "pools",
                "updates",
                "cockpit",
                "jobs",
                "idea",
                "eras",
                "interfaces"
            ]
        );
        let edition = plan.projection.view.edition.as_ref().unwrap();
        let labels = |stem: &str| {
            let record = edition
                .records
                .iter()
                .find(|record| record.route == format!("z/{stem}"))
                .expect(stem);
            record
                .fields
                .iter()
                .map(|field| field.label.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels("retry"), ["Cue", "Claim"]);
        assert_eq!(labels("jobs"), ["Claim"]);
    }

    /// The stored track pages `bob albums sync` wrote for the bound story
    /// fixture, keyed by vault path.
    pub(in crate::native::highlights_ref::note_snapshot) fn story_track_pages(
    ) -> Vec<(String, String)> {
        let golden = fs::read_to_string(story_dir().join("bound.golden.md"))
            .expect("golden");
        golden
            .split("==> ")
            .filter_map(|part| part.split_once(" <==\n"))
            .filter(|(path, _)| path.starts_with("z/tracks/"))
            .map(|(path, text)| {
                let text = format!("{}\n", text.trim_end_matches('\n'));
                (path.to_owned(), text)
            })
            .collect()
    }

    /// The nested fixture with its stored parent and leaf track pages.
    pub(in crate::native::highlights_ref::note_snapshot) fn nested_track_files(
    ) -> Vec<(String, String)> {
        let mut files = nested_files();
        files.push((
            "eat/tracks/section/what.md".to_string(),
            track_page("section", "what", "Stored summary."),
        ));
        files.push((
            "eat/tracks/section/what/macros/inner.md".to_string(),
            track_page("section", "inner", "Stored summary."),
        ));
        files
    }

    /// Byte goldens for every album-family print the kept-universe loader
    /// must reproduce: a parent track, a leaf track, and a bound story
    /// album's track.
    #[test]
    fn track_edition_projection_goldens() {
        let files = nested_track_files();
        let (parent, plan) =
            project_fixture(files.clone(), "eat/tracks/section/what.md");
        assert_eq!(plan.album.kind, EditionKind::Track);
        assert_golden(&parent, "track-parent");
        let (leaf, plan) =
            project_fixture(files, "eat/tracks/section/what/macros/inner.md");
        assert_eq!(plan.album.kind, EditionKind::Track);
        assert_golden(&leaf, "track-leaf");

        let mut story = story_files(true);
        story.extend(story_track_pages());
        let (memory, plan) =
            project_fixture(story, "z/tracks/section/parts/memory.md");
        assert_eq!(plan.album.kind, EditionKind::Track);
        assert_golden(&memory, "track-story-memory");
    }

    /// Every printed track agrees with the page `bob albums sync` stored:
    /// same order, same numbers, nested folds and all. The stored pages come
    /// from the golden the CLI test pins.
    #[test]
    fn bound_track_editions_match_their_stored_pages() {
        let golden = fs::read_to_string(story_dir().join("bound.golden.md"))
            .expect("golden");
        let pages = golden
            .split("==> ")
            .filter_map(|part| part.split_once(" <==\n"))
            .filter(|(path, _)| path.starts_with("z/tracks/"))
            .map(|(path, text)| {
                let text = format!("{}\n", text.trim_end_matches('\n'));
                (path.to_owned(), text)
            })
            .collect::<Vec<_>>();
        assert!(pages.len() > 10, "{}", pages.len());
        let mut files = story_files(true);
        files.extend(pages.clone());
        for (path, stored) in pages {
            let (_, plan) = project_fixture(files.clone(), &path);
            assert_eq!(
                edition_record_stems(&plan),
                stored_page_record_stems(&stored, "z"),
                "{path}"
            );
            // A title such as "2.5 Updates a Day" reads as a number on the
            // pages that have none.
            let tokens = if stored.contains("section_numbers: true") {
                stored_outline_tokens(&stored)
            } else {
                Default::default()
            };
            assert_eq!(edition_outline_tokens(&plan), tokens, "{path}");
        }
    }
}
