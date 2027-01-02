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
pub(crate) mod tests;
