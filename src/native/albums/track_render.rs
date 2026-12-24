//! Deterministic Markdown rendering for stored album track projections.

use std::collections::HashMap;

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use super::{track_ancestors, track_link, TrackMembership};
use crate::native::{
    albums::{
        grouping::{group_album_records, GroupingRecord, RecordGrouping},
        index::{tally_text, RecordNouns},
        projection::{
            classify_grouping_member_fields, featured_grouping_field_keys,
            record_chrome, FieldDisplay,
        },
        prose_binding::HOST_FIELD,
        prose_story::{Place, Story},
        report::{resolved_plural, resolved_singular},
        walk::sanitize_walk_label,
        AlbumDeclaration,
    },
    markdown::{
        atx_heading, closes_fence, fence_marker,
        section_number::{escape_leading_section_number, SectionCounter},
        setext_underline, MarkdownFence,
    },
    notebooks::catalog::inert_text,
    records::{
        choice_outline::ChoiceOutline,
        schema::{effective_description, FieldKind, RecordType},
        yaml_string_scalar,
    },
};

// Stay at 1 so existing signed pages classify Stale and the next sync adds `parent`.
const TRACK_VERSION: u32 = 1;

/// Chrome-stripped record bodies, projected once per sync and offset per
/// placement so a record can appear on its page and every ancestor chapter.
/// The cached value also carries the hidden-note root count so the page
/// tally and the per-record meta line can report it without re-scanning.
#[derive(Debug, Default)]
pub(crate) struct TrackBodyCache {
    bodies: HashMap<String, CachedBody>,
}

#[derive(Debug)]
struct CachedBody {
    body: String,
    hidden: usize,
}

impl TrackBodyCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn projected(
        &mut self,
        path: &str,
        raw: &str,
        album_stem: &str,
    ) -> (&str, usize) {
        let entry = self.bodies.entry(path.to_owned()).or_insert_with(|| {
            let (body, hidden) = projected_member_body(raw, album_stem);
            CachedBody { body, hidden }
        });
        (entry.body.as_str(), entry.hidden)
    }
}

/// State of one exact planned track path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackState {
    Current,
    Missing,
    Stale,
    Edited,
}

/// Render a track from the album declaration and its already-projected
/// membership. `all_records` supplies the album-wide featured-field rule;
/// `all_tracks_of_field` is in declared choice order for the ring.
#[cfg(test)]
fn render_track(
    declaration: &AlbumDeclaration,
    record_type: &RecordType,
    membership: &TrackMembership,
    member_texts: &HashMap<String, String>,
    all_tracks_of_field: &[TrackMembership],
    all_records: &[GroupingRecord],
) -> String {
    let mut cache = TrackBodyCache::new();
    render_track_with_cache(
        declaration,
        record_type,
        membership,
        member_texts,
        all_tracks_of_field,
        all_records,
        None,
        &mut cache,
    )
}

/// Render a track, reusing chrome-stripped bodies from `cache`. On a prose
/// album `story` nests each fold under its anchor on section pages;
/// `membership` already lists its members in story order.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_track_with_cache(
    declaration: &AlbumDeclaration,
    record_type: &RecordType,
    membership: &TrackMembership,
    member_texts: &HashMap<String, String>,
    all_tracks_of_field: &[TrackMembership],
    all_records: &[GroupingRecord],
    story: Option<&Story>,
    cache: &mut TrackBodyCache,
) -> String {
    let field = record_type
        .field(&membership.field)
        .expect("track membership names a declared field");
    let album_link = yaml_string_scalar(&format!("[[{}]]", declaration.stem));
    // Nested outline state: ancestors root-first, parent key when nested.
    // Flat fields and list fields stay on the album hub with today's bytes.
    let outline = if field.list {
        None
    } else {
        declaration.effective_outline(&membership.field)
    };
    let parent_key = outline
        .as_ref()
        .and_then(|outline| outline.node(&membership.value))
        .and_then(|node| node.parent.clone());
    let parent_link = match (&outline, &parent_key) {
        (Some(_), Some(parent)) => {
            let parent_ancestors =
                track_ancestors(declaration, &membership.field, parent);
            let target = track_link(
                &declaration.stem,
                &membership.field,
                &parent_ancestors,
                parent,
            );
            yaml_string_scalar(&format!("[[{target}]]"))
        }
        _ => album_link.clone(),
    };
    let mut out = String::from("---\n");
    out.push_str(&format!("parent: {parent_link}\n"));
    out.push_str(&format!("type: {}\n", yaml_string_scalar("[[track]]")));
    out.push_str(&format!("album: {album_link}\n"));
    out.push_str(&format!(
        "track_field: {}\n",
        yaml_string_scalar(&membership.field)
    ));
    out.push_str(&format!(
        "track_value: {}\n",
        yaml_string_scalar(&membership.value)
    ));
    if let Some(parent) = &parent_key {
        out.push_str(&format!(
            "track_parent: {}\n",
            yaml_string_scalar(parent)
        ));
    }
    out.push_str(&format!(
        "title: {}\n",
        yaml_string_scalar(&membership.label)
    ));
    if let Some(summary) = track_choice_description(
        record_type,
        &membership.field,
        &membership.value,
    ) {
        out.push_str(&format!("summary: {}\n", yaml_string_scalar(&summary)));
    }
    let numbered = field.is_numbered();
    if numbered {
        out.push_str("section_numbers: true\n");
    }
    out.push_str("aliases:\n");
    let alias = track_alias(declaration, record_type, membership);
    out.push_str(&format!("  - {}\n", yaml_string_scalar(&alias)));
    out.push_str("---\n\n");

    out.push_str(&render_track_walk_line(
        declaration,
        membership,
        all_tracks_of_field,
    ));
    out.push_str("\n\n");

    let children =
        chapter_children(outline, &membership.value, all_tracks_of_field);
    let is_parent = !children.is_empty();
    let tally =
        track_tally_head(declaration, record_type, membership, is_parent);
    let plural = resolved_plural(declaration);
    let singular = resolved_singular(declaration);
    let member_noun = inert_text(&singular.to_lowercase());
    let album_label =
        sanitize_walk_label(&declaration.title, &declaration.stem);
    let mut hidden_total = 0usize;
    for member in &membership.members {
        let raw = member_texts
            .get(&member.path)
            .map(String::as_str)
            .unwrap_or("");
        let (_, hidden) = cache.projected(&member.path, raw, &declaration.stem);
        hidden_total += hidden;
    }
    let hidden_suffix = if hidden_total > 0 {
        format!(
            " · {}",
            crate::native::highlights_ref::note_snapshot::album::hidden_notes_phrase(
                hidden_total
            )
        )
    } else {
        String::new()
    };
    if let Some(lede) = track_choice_description(
        record_type,
        &membership.field,
        &membership.value,
    ) {
        out.push_str(&format!(
            "> [!track] {tally}{hidden_suffix} _{}_\n",
            inert_text(&lede)
        ));
        out.push_str(">\n");
    } else {
        out.push_str(&format!("> [!track] {tally}{hidden_suffix}\n"));
    }
    let relation = if field.list { "includes" } else { "is" };
    let nested_clause = if is_parent { " or nested under it" } else { "" };
    out.push_str(&format!(
        "> Every {member_noun} in [[{}|{}]] whose {} {relation} {}{nested_clause}{}\n",
        declaration.stem,
        album_label,
        inert_text(&field.label),
        inert_text(&membership.label),
        if membership.members.is_empty() {
            empty_track_instruction(
                declaration,
                &singular,
                &membership.field,
                &membership.value,
            )
        } else {
            ".".to_owned()
        }
    ));
    out.push_str(&format!(
        "> Generated by `bob albums sync` — edit the {}, not this page.\n",
        inert_text(&plural)
    ));

    let featured_keys = featured_grouping_field_keys(
        &record_type.fields,
        all_records,
        story.is_some(),
    );
    let ctx = TrackRenderCtx {
        declaration,
        record_type,
        field,
        track_value: &membership.value,
        member_texts,
        all_tracks: all_tracks_of_field,
        featured_keys: &featured_keys,
        outline,
        numbered,
        story,
    };
    let mut counter = SectionCounter::new();
    ctx.render_own_records(membership, 0, cache, &mut out, &mut counter);
    for child in children {
        ctx.render_section(child, 1, cache, &mut out, &mut counter);
    }

    // The renderer owns LF and exactly one final newline, independent of the
    // source notes' line endings.
    let content = format!("{}\n", out.trim_end_matches('\n'));
    let digest = link_blind_digest(&content);
    format!("{content}<!-- bob:track v{TRACK_VERSION} sha256:{digest} -->\n")
}

/// Group a track's members with the same album rule used by its stored tally.
pub(crate) fn track_membership_grouping(
    declaration: &AlbumDeclaration,
    fields: &[crate::native::records::schema::RecordField],
    members: &[GroupingRecord],
) -> RecordGrouping {
    // An album with tracks has a choices field, so no track groups by root.
    group_album_records(declaration, fields, members, None, None)
}

fn render_track_walk_line(
    declaration: &AlbumDeclaration,
    membership: &TrackMembership,
    all_tracks_of_field: &[TrackMembership],
) -> String {
    // Sibling ring: same field and same parent, in sibling pre-order.
    // Flat fields keep today's ring over every declared choice.
    let outline = declaration.effective_outline(&membership.field);
    let hub = match &outline {
        Some(outline) => {
            match outline
                .node(&membership.value)
                .and_then(|node| node.parent.clone())
            {
                Some(parent) => {
                    let parent_ancestors = track_ancestors(
                        declaration,
                        &membership.field,
                        &parent,
                    );
                    let target = track_link(
                        &declaration.stem,
                        &membership.field,
                        &parent_ancestors,
                        &parent,
                    );
                    let label = outline
                        .node(&parent)
                        .map(|node| node.label.as_str())
                        .unwrap_or(parent.as_str());
                    format!(
                        "[[{target}|↑ {}]]",
                        sanitize_walk_label(label, &parent)
                    )
                }
                None => {
                    let hub_label = sanitize_walk_label(
                        &declaration.title,
                        &declaration.stem,
                    );
                    format!("[[{}|↑ {}]]", declaration.stem, hub_label)
                }
            }
        }
        None => {
            let hub_label =
                sanitize_walk_label(&declaration.title, &declaration.stem);
            format!("[[{}|↑ {}]]", declaration.stem, hub_label)
        }
    };
    let ring: Vec<&TrackMembership> = match &outline {
        Some(outline) => {
            let parent = outline
                .node(&membership.value)
                .and_then(|node| node.parent.clone());
            all_tracks_of_field
                .iter()
                .filter(|entry| {
                    entry.field == membership.field
                        && outline
                            .node(&entry.value)
                            .and_then(|node| node.parent.clone())
                            == parent
                })
                .collect()
        }
        None => all_tracks_of_field
            .iter()
            .filter(|entry| entry.field == membership.field)
            .collect(),
    };
    // Single-sibling rings (including today's one-value rule) link only up.
    let Some(index) = ring
        .iter()
        .position(|entry| entry.value == membership.value)
    else {
        return hub;
    };
    if ring.len() < 2 {
        return hub;
    }
    let previous = ring[(index + ring.len() - 1) % ring.len()];
    let next = ring[(index + 1) % ring.len()];
    let previous_path =
        track_path_text(declaration, &membership.field, &previous.value);
    let next_path =
        track_path_text(declaration, &membership.field, &next.value);
    format!(
        "[[{previous_path}|‹ {}]] · {hub} · [[{next_path}|{} ›]]",
        sanitize_walk_label(&previous.label, &previous.value),
        sanitize_walk_label(&next.label, &next.value),
    )
}

fn track_path_text(
    declaration: &AlbumDeclaration,
    field: &str,
    value: &str,
) -> String {
    let ancestors = track_ancestors(declaration, field, value);
    track_link(&declaration.stem, field, &ancestors, value)
}

fn empty_track_instruction(
    declaration: &AlbumDeclaration,
    singular: &str,
    field: &str,
    value: &str,
) -> String {
    format!(
        " lands here. Set `{field}: {value}` on a {singular}, or capture `Title @{}/` with `- {field}:: {value}`.",
        declaration.stem
    )
}

/// Direct child pages of `value` in sibling order.
pub(crate) fn chapter_children<'a>(
    outline: Option<&ChoiceOutline>,
    value: &str,
    all_tracks: &'a [TrackMembership],
) -> Vec<&'a TrackMembership> {
    let Some(outline) = outline else {
        return Vec::new();
    };
    outline
        .children(value)
        .into_iter()
        .filter_map(|node| {
            all_tracks.iter().find(|track| track.value == node.key)
        })
        .collect()
}

/// Callout head: inclusive tally, plus the parent split when both sides
/// of the subtree are occupied.
pub(crate) fn track_tally_head(
    declaration: &AlbumDeclaration,
    record_type: &RecordType,
    membership: &TrackMembership,
    is_parent: bool,
) -> String {
    let grouping = track_membership_grouping(
        declaration,
        &record_type.fields,
        &membership.members,
    );
    let mut tally_grouping = grouping.clone();
    if grouping.group_field.as_deref() == Some(membership.field.as_str()) {
        tally_grouping.groups.clear();
        tally_grouping.needs = None;
        tally_grouping.needs_status = 0;
    }
    let plural = resolved_plural(declaration);
    let singular = resolved_singular(declaration);
    let tally = tally_text(
        &RecordNouns {
            singular: &singular,
            plural: &plural,
        },
        &tally_grouping,
        membership.members.len(),
    );
    if !is_parent {
        return tally;
    }
    let direct = membership.direct_members.len();
    let nested = membership.members.len().saturating_sub(direct);
    let split = match (direct, nested) {
        (_, 0) => None,
        (0, _) => Some("all in subtracks".to_owned()),
        (here, nested) => Some(format!("{here} here, {nested} in subtracks")),
    };
    insert_tally_split(&tally, split.as_deref())
}

/// Album-qualified alias shared by stored track pages and printed editions.
pub(crate) fn track_alias(
    declaration: &AlbumDeclaration,
    record_type: &RecordType,
    membership: &TrackMembership,
) -> String {
    let field = record_type
        .field(&membership.field)
        .expect("track membership names a declared field");
    let outline = if field.list {
        None
    } else {
        declaration.effective_outline(&membership.field)
    };
    let ancestors = outline
        .as_ref()
        .and_then(|outline| outline.node(&membership.value))
        .map(|node| node.ancestors.as_slice())
        .unwrap_or_default();
    if let Some(outline) = outline.filter(|_| !ancestors.is_empty()) {
        let ancestor_labels = ancestors
            .iter()
            .filter_map(|key| outline.node(key))
            .map(|node| node.label.as_str())
            .collect::<Vec<_>>()
            .join(" › ");
        format!(
            "{} · {} · {ancestor_labels} › {}",
            declaration.title, field.label, membership.label
        )
    } else {
        format!(
            "{} · {} · {}",
            declaration.title, field.label, membership.label
        )
    }
}

fn insert_tally_split(tally: &str, split: Option<&str>) -> String {
    let Some(split) = split else {
        return tally.to_owned();
    };
    match tally.split_once(" · ") {
        Some((count, rest)) => format!("{count} · {split} · {rest}"),
        None => format!("{tally} · {split}"),
    }
}

/// Markdown heading at `level`, or a bold paragraph past H6.
fn heading_at(level: usize, title: &str) -> String {
    let title = title.trim();
    if level == 0 {
        return title.to_owned();
    }
    if level > 6 {
        format!("**{title}**")
    } else {
        format!("{} {title}", "#".repeat(level))
    }
}

/// Outline heading on a numbered page: prose-style number plus the N-T8
/// escape, with the number preceding any emoji.
///
/// `number` is `None` for past-H6 bold fallbacks and for records outside the
/// draft, which still escape their titles. Unnumbered pages never call this helper, so they stay
/// byte-identical.
fn outline_heading(level: usize, title: &str, number: Option<&str>) -> String {
    let escaped = escape_leading_section_number(title.trim());
    let title = escaped.as_ref();
    if level == 0 {
        return title.to_owned();
    }
    if level > 6 {
        return format!("**{title}**");
    }
    match number {
        Some(number) => format!("{} {number} {title}", "#".repeat(level)),
        None => format!("{} {title}", "#".repeat(level)),
    }
}

struct TrackRenderCtx<'a> {
    declaration: &'a AlbumDeclaration,
    record_type: &'a RecordType,
    field: &'a crate::native::records::schema::RecordField,
    track_value: &'a str,
    member_texts: &'a HashMap<String, String>,
    all_tracks: &'a [TrackMembership],
    featured_keys: &'a [String],
    outline: Option<&'a ChoiceOutline>,
    numbered: bool,
    story: Option<&'a Story>,
}

impl TrackRenderCtx<'_> {
    fn render_own_records(
        &self,
        membership: &TrackMembership,
        depth: usize,
        cache: &mut TrackBodyCache,
        out: &mut String,
        counter: &mut SectionCounter,
    ) {
        let mut draft_ended = false;
        for member in &membership.direct_members {
            let place = self.story.map_or(Place::Beat, |story| {
                story.place_on(&self.field.key, &member.path)
            });
            if place == Place::Parked && !draft_ended {
                out.push_str("\n_Not in this draft_\n");
                draft_ended = true;
            }
            self.render_member(member, depth, place, cache, out, counter);
        }
    }

    fn render_section(
        &self,
        child: &TrackMembership,
        depth: usize,
        cache: &mut TrackBodyCache,
        out: &mut String,
        counter: &mut SectionCounter,
    ) {
        let level = 1 + depth;
        let raw_title = sanitize_walk_label(&child.label, &child.value);
        let heading = if self.numbered {
            if level <= 6 {
                let number = counter.next(depth);
                outline_heading(level, &raw_title, Some(number.as_str()))
            } else {
                outline_heading(level, &raw_title, None)
            }
        } else {
            heading_at(level, &raw_title)
        };
        let path =
            track_path_text(self.declaration, &child.field, &child.value);
        let field_label = inert_text(&self.field.label);
        let grandchildren =
            chapter_children(self.outline, &child.value, self.all_tracks);
        let tally = track_tally_head(
            self.declaration,
            self.record_type,
            child,
            !grandchildren.is_empty(),
        );
        out.push_str(&format!(
            "\n{heading}\n\n[[{path}|↓ {field_label}]] · {tally}\n"
        ));
        if let Some(lede) = track_choice_description(
            self.record_type,
            &child.field,
            &child.value,
        ) {
            out.push_str(&format!("\n*{}*\n", inert_text(&lede)));
        }
        if child.members.is_empty() {
            return;
        }
        self.render_own_records(child, depth, cache, out, counter);
        for grandchild in grandchildren {
            self.render_section(grandchild, depth + 1, cache, out, counter);
        }
    }

    fn render_member(
        &self,
        member: &GroupingRecord,
        depth: usize,
        place: Place,
        cache: &mut TrackBodyCache,
        out: &mut String,
        counter: &mut SectionCounter,
    ) {
        let nested = place == Place::Fold;
        let depth = depth + usize::from(nested);
        let mut typed = classify_grouping_member_fields(
            member,
            &self.record_type.fields,
            self.featured_keys,
            None,
            member.created.unwrap_or_else(|| {
                NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid epoch")
            }),
            &self.declaration.stem,
            self.story.is_some(),
        );
        if nested {
            // The heading above already names the host.
            typed.retain(|value| value.key != HOST_FIELD);
        }
        let raw = self
            .member_texts
            .get(&member.path)
            .map(String::as_str)
            .unwrap_or("");
        let (body, hidden) = {
            let (projected, hidden) =
                cache.projected(&member.path, raw, &self.declaration.stem);
            (
                demote_and_neutralize(
                    projected,
                    &self.declaration.stem,
                    &member.stem,
                    depth,
                ),
                hidden,
            )
        };
        let meta = render_member_meta(
            self.declaration,
            member,
            &typed,
            self.field,
            self.track_value,
            hidden,
        );
        let level = 2 + depth;
        let raw_title = sanitize_walk_label(&member.title, &member.stem);
        let heading = if self.numbered {
            if level > 6 || place == Place::Parked {
                outline_heading(level, &raw_title, None)
            } else {
                let number = counter.next(level - 1);
                outline_heading(level, &raw_title, Some(number.as_str()))
            }
        } else {
            heading_at(level, &raw_title)
        };
        out.push_str(&format!("\n{heading}\n\n{meta}\n"));
        if let Some(cue) = typed.iter().find_map(|value| match &value.display {
            FieldDisplay::Cue { text } => Some(inert_text(text)),
            _ => None,
        }) {
            out.push_str(&format!("\n_Cue — {cue}_\n"));
        }
        if let Some(featured) = typed
            .iter()
            .find(|value| self.featured_keys.contains(&value.key))
        {
            match &featured.display {
                FieldDisplay::Featured { text } => {
                    out.push('\n');
                    out.push_str(&render_featured(
                        &featured.label,
                        text,
                        &self.declaration.stem,
                        &member.stem,
                    ));
                    out.push('\n');
                }
                FieldDisplay::FeaturedStub => {
                    out.push_str("\n> *Not written yet*\n");
                }
                _ => {}
            }
        }
        if !body.trim().is_empty() {
            out.push('\n');
            out.push_str(&body);
            out.push('\n');
        }
    }
}

fn render_member_meta(
    declaration: &AlbumDeclaration,
    member: &GroupingRecord,
    typed_fields: &[crate::native::albums::projection::AlbumField],
    track_field: &crate::native::records::schema::RecordField,
    track_value: &str,
    hidden_notes: usize,
) -> String {
    let singular = resolved_singular(declaration);
    let record_label = capitalize_first(&singular);
    let mut parts = vec![format!(
        "[[{}/{}|↗ {}]]",
        declaration.stem,
        member.stem,
        inert_text(&record_label)
    )];

    let mut own_values = Vec::new();
    if let Some((_, crate::native::records::IndexedFieldValue::List(items))) =
        member
            .fields
            .iter()
            .find(|(key, _)| key == &track_field.key)
    {
        for item in items.iter().filter(|item| item.as_str() != track_value) {
            if let Some(label) = track_choice_label(track_field, item) {
                let label = inert_text(&label);
                if !own_values.contains(&label) {
                    own_values.push(label);
                }
            }
        }
    }
    let mut index = 0;
    while index < typed_fields.len() {
        let typed = &typed_fields[index];
        if typed.key == "created" {
            index += 1;
            continue;
        }
        if typed.key == track_field.key {
            while typed_fields
                .get(index)
                .is_some_and(|value| value.key == track_field.key)
            {
                index += 1;
            }
            if track_field.list && !own_values.is_empty() {
                parts.push(format!("also {}", own_values.join(", ")));
            }
            continue;
        }
        if matches!(&typed.display, FieldDisplay::Choice { .. }) {
            let key = typed.key.as_str();
            let start = index;
            while typed_fields.get(index).is_some_and(|value| {
                value.key == key
                    && matches!(&value.display, FieldDisplay::Choice { .. })
            }) {
                index += 1;
            }
            let labels = typed_fields[start..index]
                .iter()
                .filter_map(|value| match &value.display {
                    FieldDisplay::Choice { label, .. } => {
                        Some(inert_text(label))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            if !labels.is_empty() {
                parts.push(labels.join(", "));
            }
            continue;
        }
        match &typed.display {
            FieldDisplay::Choice { .. } => unreachable!("handled above"),
            FieldDisplay::Featured { .. }
            | FieldDisplay::FeaturedStub
            | FieldDisplay::Cue { .. } => {}
            FieldDisplay::MetaText { label, text } => parts.push(format!(
                "{}: {}",
                inert_text(label),
                inert_text(text)
            )),
            FieldDisplay::MetaNumber { label, raw, .. } => parts.push(format!(
                "{}: {}",
                inert_text(label),
                inert_text(raw)
            )),
            FieldDisplay::MetaLink { label, raw, .. } => {
                parts.push(format!("{}: {}", inert_text(label), raw))
            }
            FieldDisplay::MetaUrl { label, host, url } => parts.push(format!(
                "{}: [{} ↗]({})",
                inert_text(label),
                inert_text(host),
                url
            )),
            FieldDisplay::MetaDate { label, date } => parts.push(format!(
                "{}: {}",
                inert_text(label),
                date.format("%Y-%m-%d")
            )),
            FieldDisplay::MissingRequired { label } => {
                parts.push(format!("⚠️ {} missing", inert_text(label)));
            }
            FieldDisplay::Invalid { label, raw } => parts.push(format!(
                "⚠️ {}: {}",
                inert_text(label),
                inert_text(raw)
            )),
        }
        index += 1;
    }
    parts.extend(
        member
            .created
            .map(|date| format!("Added {}", date.format("%Y-%m-%d"))),
    );
    if hidden_notes > 0 {
        parts.push(
            crate::native::highlights_ref::note_snapshot::album::hidden_notes_phrase(
                hidden_notes,
            ),
        );
    }
    parts.join(" · ")
}

fn track_choice_label(
    field: &crate::native::records::schema::RecordField,
    value: &str,
) -> Option<String> {
    let crate::native::records::schema::FieldKind::Choices(choices) =
        &field.kind
    else {
        return None;
    };
    choices
        .iter()
        .find(|choice| choice.value == value)
        .map(|choice| choice.label.clone())
}

/// Effective plain-text description for a track's choice, or `None` when the
/// field is not a Choices field, the choice is undescribed, or its
/// description is an invalid-YAML sentinel. Invalid descriptions never reach
/// stored bytes, so undescribed pages render byte-identical to today.
pub(crate) fn track_choice_description(
    record_type: &RecordType,
    field_key: &str,
    value: &str,
) -> Option<String> {
    let field = record_type.field(field_key)?;
    let FieldKind::Choices(choices) = &field.kind else {
        return None;
    };
    let choice = choices.iter().find(|choice| choice.value == value)?;
    effective_description(choice.description.as_deref()).map(str::to_owned)
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

fn render_featured(
    label: &str,
    text: &str,
    album_stem: &str,
    member_stem: &str,
) -> String {
    let safe = transform_prose_lines(text, album_stem, member_stem);
    let mut out = format!("> [!quote] {}\n", inert_text(label));
    if safe.trim().is_empty() {
        out.push_str("> *Not written yet*\n");
        return out.trim_end().to_owned();
    }
    for line in safe.lines() {
        out.push_str("> ");
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

fn projected_member_body(raw: &str, album_stem: &str) -> (String, usize) {
    let hidden = crate::native::markdown::hidden_notes::hide_record_notes(raw);
    let tidy =
        crate::native::records::notes_section::strip_empty_notes_sections(
            &hidden.text,
        )
        .unwrap_or_else(|| hidden.text.clone());
    let title = frontmatter_title(&tidy);
    let tidy = title
        .as_deref()
        .and_then(|title| {
            crate::native::records::notes_section::strip_redundant_h1_for_album(
                &tidy,
                title,
                Some(album_stem),
            )
            .after
        })
        .unwrap_or(tidy);
    let chrome =
        record_chrome(tidy.trim_start_matches('\u{feff}'), album_stem, false);
    (chrome.body_text, hidden.hidden)
}

fn frontmatter_title(raw: &str) -> Option<String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let (frontmatter, _) =
        crate::native::highlights_ref::split_frontmatter(raw)?;
    let value: serde_yaml::Value =
        serde_yaml::from_str(&frontmatter.join("\n")).ok()?;
    value.get("title")?.as_str().map(str::to_owned)
}

fn demote_and_neutralize(
    body: &str,
    album_stem: &str,
    member_stem: &str,
    offset: usize,
) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let mut out = Vec::new();
    let mut fence: Option<MarkdownFence> = None;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if let Some(open) = fence {
            out.push(line.to_owned());
            if closes_fence(line, open) {
                fence = None;
            }
            index += 1;
            continue;
        }
        if let Some(open) = fence_marker(line) {
            out.push(line.to_owned());
            fence = Some(open);
            index += 1;
            continue;
        }
        if let Some((level, title)) = atx_heading(line) {
            out.push(transform_prose_line(
                &demoted_heading(level, title, offset),
                album_stem,
                member_stem,
            ));
            index += 1;
            continue;
        }
        if !line.trim().is_empty()
            && let Some(next) = lines.get(index + 1)
            && let Some(level) = setext_underline(next)
        {
            out.push(transform_prose_line(
                &demoted_heading(level, line.trim(), offset),
                album_stem,
                member_stem,
            ));
            index += 2;
            continue;
        }
        out.push(transform_prose_line(line, album_stem, member_stem));
        index += 1;
    }
    out.join("\n").trim().to_owned()
}

fn demoted_heading(level: usize, title: &str, offset: usize) -> String {
    heading_at(level.max(2) + 1 + offset, title)
}

fn transform_prose_lines(
    text: &str,
    album_stem: &str,
    member_stem: &str,
) -> String {
    text.lines()
        .map(|line| transform_prose_line(line, album_stem, member_stem))
        .collect::<Vec<_>>()
        .join("\n")
}

fn transform_prose_line(
    line: &str,
    album_stem: &str,
    member_stem: &str,
) -> String {
    let without_block_id = strip_block_id(line);
    let linked = rewrite_self_links(&without_block_id, album_stem, member_stem);
    let footnotes = namespace_footnotes(&linked, member_stem);
    neutralize_task_line(&footnotes)
}

fn strip_block_id(line: &str) -> String {
    let Some(occurrence) =
        crate::native::collect_done::block_id_occurrences_in_text(line)
            .into_iter()
            .next()
    else {
        return line.to_owned();
    };
    line[..occurrence.start.saturating_sub(1)]
        .trim_end()
        .to_owned()
}

fn namespace_footnotes(line: &str, member_stem: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while let Some(relative) = line[cursor..].find("[^") {
        let start = cursor + relative;
        out.push_str(&line[cursor..start]);
        let id_start = start + 2;
        let Some(end_relative) = line[id_start..].find(']') else {
            out.push_str(&line[start..]);
            return out;
        };
        let end = id_start + end_relative;
        let id = &line[id_start..end];
        if id.is_empty() || id.starts_with(&format!("{member_stem}-")) {
            out.push_str(&line[start..=end]);
        } else {
            out.push_str("[^");
            out.push_str(member_stem);
            out.push('-');
            out.push_str(id);
            out.push(']');
        }
        cursor = end + 1;
    }
    out.push_str(&line[cursor..]);
    out
}

fn rewrite_self_links(
    line: &str,
    album_stem: &str,
    member_stem: &str,
) -> String {
    let route = format!("{album_stem}/{member_stem}");
    let mut out = String::with_capacity(line.len() + route.len());
    let mut cursor = 0;
    while let Some(relative) = line[cursor..].find("[[") {
        let start = cursor + relative;
        out.push_str(&line[cursor..start]);
        let inner_start = start + 2;
        let Some(end_relative) = line[inner_start..].find("]]") else {
            out.push_str(&line[start..]);
            return out;
        };
        let end = inner_start + end_relative;
        let inner = &line[inner_start..end];
        let (target, alias) = inner.split_once('|').unwrap_or((inner, ""));
        out.push_str("[[");
        if target.starts_with('#') {
            out.push_str(&route);
        }
        out.push_str(target);
        if !alias.is_empty() || inner.contains('|') {
            out.push('|');
            out.push_str(alias);
        }
        out.push_str("]]");
        cursor = end + 2;
    }
    out.push_str(&line[cursor..]);
    out
}

fn neutralize_task_line(line: &str) -> String {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    let Some(bullet) = rest.chars().next() else {
        return line.to_owned();
    };
    if !matches!(bullet, '-' | '*' | '+') {
        return line.to_owned();
    }
    let after_bullet = &rest[bullet.len_utf8()..];
    if !after_bullet.starts_with(' ') && !after_bullet.starts_with('\t') {
        return line.to_owned();
    }
    let check = after_bullet.trim_start_matches([' ', '\t']);
    let Some(marked) = check.strip_prefix('[') else {
        return line.to_owned();
    };
    let Some(mark) = marked.chars().next() else {
        return line.to_owned();
    };
    if !matches!(mark, ' ' | 'x' | 'X')
        || !marked[mark.len_utf8()..].starts_with(']')
    {
        return line.to_owned();
    }
    let tail = &marked[mark.len_utf8() + 1..];
    if !tail.is_empty() && !tail.starts_with(' ') && !tail.starts_with('\t') {
        return line.to_owned();
    }
    let glyph = if mark == ' ' { '☐' } else { '☑' };
    let tail = tail.trim_start_matches([' ', '\t']);
    let mut out = String::with_capacity(line.len());
    out.push_str(&line[..indent]);
    out.push(bullet);
    out.push(' ');
    out.push(glyph);
    if !tail.is_empty() {
        out.push(' ');
        out.push_str(tail);
    }
    out
}

/// SHA-256 of Markdown after every wikilink or embed target becomes `[[]]`.
pub(crate) fn link_blind_digest(text: &str) -> String {
    hex::encode(Sha256::digest(collapse_wikilinks(text).as_bytes()))
}

fn collapse_wikilinks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        let remaining = &text[cursor..];
        let embed = remaining.starts_with("![[");
        let link = remaining.starts_with("[[");
        if embed || link {
            let inner_start = cursor + if embed { 3 } else { 2 };
            if let Some(relative_end) = text[inner_start..].find("]]") {
                let end = inner_start + relative_end + 2;
                out.push_str("[[]]");
                cursor = end;
                continue;
            }
        }
        let next = remaining.chars().next().expect("cursor is in string");
        out.push(next);
        cursor += next.len_utf8();
    }
    out
}

/// Read a valid final track trailer as `(version, digest)`.
#[cfg(test)]
fn parse_trailer(text: &str) -> Option<(u32, String)> {
    trailer_content(text).map(|(version, digest, _)| (version, digest))
}

fn trailer_content(text: &str) -> Option<(u32, String, &str)> {
    let without_final_lf = text.strip_suffix('\n').unwrap_or(text);
    let line_start = without_final_lf.rfind('\n').map_or(0, |index| index + 1);
    let line = without_final_lf[line_start..].trim_end_matches('\r');
    let rest = line.strip_prefix("<!-- bob:track v")?;
    let (version, rest) = rest.split_once(" sha256:")?;
    let version = version.parse::<u32>().ok()?;
    let digest = rest.strip_suffix(" -->")?;
    if digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some((version, digest.to_ascii_lowercase(), &text[..line_start]))
}

/// Classify an existing exact track path against its newly-rendered bytes.
pub(crate) fn classify_track(
    existing: Option<&str>,
    rendered: &str,
) -> TrackState {
    let Some(existing) = existing else {
        return TrackState::Missing;
    };
    if existing == rendered {
        return TrackState::Current;
    }
    if let Some((version, digest, content)) = trailer_content(existing) {
        if version == TRACK_VERSION
            && link_blind_digest(content).eq_ignore_ascii_case(&digest)
        {
            return TrackState::Stale;
        }
        return TrackState::Edited;
    }
    if blank_outside_frontmatter(existing) {
        TrackState::Missing
    } else {
        TrackState::Edited
    }
}

/// Whether an unplanned Markdown file carries a valid Bob track trailer.
pub(crate) fn classify_orphan(existing: &str) -> bool {
    trailer_content(existing).is_some_and(|(version, digest, content)| {
        version == TRACK_VERSION
            && link_blind_digest(content).eq_ignore_ascii_case(&digest)
    })
}

fn blank_outside_frontmatter(text: &str) -> bool {
    let normalized = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = normalized.lines().collect();
    let frontmatter =
        crate::native::albums::projection::frontmatter_line_count(&lines);
    if frontmatter == 0 {
        return normalized.trim().is_empty();
    }
    lines[frontmatter..]
        .iter()
        .all(|line| line.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use crate::native::{
        albums::parse_album_declaration, records::IndexedFieldValue,
    };

    const FIXTURES: &str = "tests/fixtures/albums/tracks";

    const ZETTEL_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: SASE Blog Zettel\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    status: {values: {seed: '🌱 Seed', done: '✅ Done'}}\n",
        "    section: {label: Section, values: {memory: '🧠 Memory', tools: '🛠️ Tools'}}\n",
        "    claim: {label: Claim}\n",
        "---\n",
    );

    const EAT_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: Eat\n",
        "record:\n",
        "  noun: restaurant\n",
        "  label: Restaurant\n",
        "  plural: restaurants\n",
        "  fields:\n",
        "    status: {label: Status, values: {liked: '💚 Liked', try: '🔖 To try'}}\n",
        "    category: {label: Category, values: {coffee: '☕ Coffee'}}\n",
        "    source: {label: Source, values: link}\n",
        "    site: {label: Site, values: url}\n",
        "    visited: {label: Visited, values: date}\n",
        "    price: {label: Price, values: number}\n",
        "---\n",
    );

    const ADVENTURES_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: Adventures\n",
        "record:\n",
        "  noun: adventure\n",
        "  label: Adventure\n",
        "  plural: adventures\n",
        "  fields:\n",
        "    status: {values: {ready: '🎒 Ready', later: '🪧 Later'}}\n",
        "    slot: {label: Slot, list: true, values: {morning: '🌅 Morning', evening: '🌙 Evening'}}\n",
        "    season: {label: Season, values: {only: '☀️ Only'}}\n",
        "    score: {label: Score, values: number}\n",
        "---\n",
    );

    fn album(text: &str, path: &str) -> AlbumDeclaration {
        parse_album_declaration(Path::new(path), text)
            .expect("fixture album declaration")
    }

    fn record(
        path: &str,
        title: &str,
        fields: Vec<(&str, IndexedFieldValue)>,
        created: Option<&str>,
    ) -> GroupingRecord {
        GroupingRecord {
            path: path.to_owned(),
            stem: Path::new(path)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            title: title.to_owned(),
            created: created.map(|date| {
                NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap()
            }),
            fields: fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        }
    }

    fn scalar(text: &str) -> IndexedFieldValue {
        IndexedFieldValue::Scalar(text.to_owned())
    }

    fn list(items: &[&str]) -> IndexedFieldValue {
        IndexedFieldValue::List(
            items.iter().map(|item| (*item).to_owned()).collect(),
        )
    }

    fn membership(
        field: &str,
        value: &str,
        label: &str,
        members: &[GroupingRecord],
    ) -> TrackMembership {
        TrackMembership {
            field: field.to_owned(),
            value: value.to_owned(),
            label: label.to_owned(),
            members: members.to_vec(),
            direct_members: members.to_vec(),
        }
    }

    fn fixture(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(FIXTURES)
            .join(name);
        fs::read_to_string(path).expect("track fixture")
    }

    fn check_golden(name: &str, rendered: &str) {
        let (_, _, content) =
            trailer_content(rendered).expect("rendered trailer");
        let digest = parse_trailer(rendered).unwrap().1;
        let expected =
            rendered.replacen(&format!("sha256:{digest}"), "sha256:GOLDEN", 1);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(FIXTURES)
            .join(format!("{name}.golden.md"));
        if std::env::var_os("UPDATE_TRACK_GOLDENS").is_some() {
            fs::write(&path, &expected).expect("write track golden");
        }
        let actual = fs::read_to_string(path).expect("expected track golden");
        assert_eq!(
            actual,
            expected,
            "track golden {name}; content bytes {}",
            content.len()
        );
    }

    fn assert_render_contract(rendered: &str) {
        assert!(!rendered.contains('\r'));
        assert!(rendered.ends_with('\n'));
        assert!(!rendered.ends_with("\n\n"));
        let (frontmatter, _) =
            crate::native::highlights_ref::split_frontmatter(rendered)
                .expect("one closed YAML frontmatter block");
        let yaml = frontmatter.join("\n");
        assert_eq!(serde_yaml::Deserializer::from_str(&yaml).count(), 1);
        let first = frontmatter.first().expect("first frontmatter key");
        assert!(
            first.starts_with("parent:"),
            "first frontmatter key should be parent, got {first}"
        );
        let mapping: serde_yaml::Mapping =
            serde_yaml::from_str(&yaml).expect("frontmatter mapping");
        let parent = mapping
            .get(serde_yaml::Value::String("parent".into()))
            .and_then(serde_yaml::Value::as_str)
            .expect("parent string");
        let album = mapping
            .get(serde_yaml::Value::String("album".into()))
            .and_then(serde_yaml::Value::as_str)
            .expect("album string");
        let has_track_parent = mapping
            .contains_key(serde_yaml::Value::String("track_parent".into()));
        if has_track_parent {
            assert_ne!(parent, album);
            assert!(parent.contains("/tracks/"));
        } else {
            assert_eq!(parent, album);
        }
        assert!(parent.starts_with("[[") && parent.ends_with("]]"));
        for line in rendered.lines() {
            assert!(
                crate::native::collect_done::block_id_occurrences_in_text(line)
                    .is_empty(),
                "block ID remained: {line}"
            );
            let trimmed = line.trim_start();
            assert!(
                !trimmed.starts_with("- [ ]")
                    && !trimmed.starts_with("- [x]")
                    && !trimmed.starts_with("- [X]"),
                "task syntax remained: {line}"
            );
        }
    }

    #[test]
    fn digest_blinds_link_and_embed_targets() {
        assert_eq!(
            link_blind_digest("a [[one|alias]] and ![[two]]\n"),
            link_blind_digest("a [[different|alias]] and ![[elsewhere]]\n")
        );
        assert_eq!(
            link_blind_digest("a [[one|alias]]\n"),
            link_blind_digest("a [[one|other]]\n")
        );
    }

    #[test]
    fn trailer_parser_and_state_classifier_cover_ownership_states() {
        let content = "---\ntitle: x\n---\n\n[[one]]\n";
        let rendered = format!(
            "{content}<!-- bob:track v1 sha256:{} -->\n",
            link_blind_digest(content)
        );
        assert_eq!(
            parse_trailer(&rendered),
            Some((1, link_blind_digest(content)))
        );
        assert_eq!(classify_track(None, &rendered), TrackState::Missing);
        assert_eq!(
            classify_track(Some(&rendered), &rendered),
            TrackState::Current
        );
        assert!(classify_orphan(&rendered));

        let rewritten = rendered.replace("[[one]]", "[[renamed]]");
        assert_eq!(
            classify_track(Some(&rewritten), &rendered),
            TrackState::Stale
        );
        assert!(classify_orphan(&rewritten));

        let edited = rendered.replace("title: x", "title: y");
        assert_eq!(
            classify_track(Some(&edited), &rendered),
            TrackState::Edited
        );
        assert!(!classify_orphan(&edited));
        assert_eq!(
            classify_track(Some("---\ntitle: T\n---\n  \n"), &rendered),
            TrackState::Missing
        );
        assert_eq!(
            classify_track(Some("not generated"), &rendered),
            TrackState::Edited
        );
    }

    #[test]
    fn body_transform_demotes_headings_and_neutralizes_active_syntax() {
        let body = "# H1\n\n## H2\n\nTitle\n-----\n\n###### H6\n\n[^1] [[#Notes]] ^anchor\n- [ ] open\n- [x] done\n```md\n## stays\n```\n";
        let transformed = demote_and_neutralize(body, "eat", "z1", 0);
        assert!(transformed.contains("### H1"));
        assert!(transformed.contains("### H2"));
        assert!(transformed.contains("### Title"));
        assert!(transformed.contains("**H6**"));
        assert!(transformed.contains("[^z1-1] [[eat/z1#Notes]]"));
        assert!(transformed.contains("- ☐ open"));
        assert!(transformed.contains("- ☑ done"));
        assert!(transformed.contains("## stays"));
        assert!(!transformed.lines().any(|line| {
            line.trim_start().starts_with("- [ ]")
                || line.trim_start().starts_with("- [x]")
        }));
    }

    #[test]
    fn zettel_track_matches_golden_and_is_structurally_tidy_invariant() {
        let declaration = album(ZETTEL_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let agent = record(
            "sase_blog_zettel/memory.md",
            "The Agent CLI",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("memory")),
                (
                    "claim",
                    scalar("Bob works best when a clear agent interface keeps tool use direct and inspectable, while still leaving every important choice visible to the person working."),
                ),
            ],
            Some("2026-11-17"),
        );
        let stub = record(
            "sase_blog_zettel/glossary.md",
            "Glossary and Decisions Memory Webs",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("memory")),
                ("claim", scalar("...")),
            ],
            Some("2026-11-21"),
        );
        let memory = membership(
            "section",
            "memory",
            "🧠 Memory",
            &[agent.clone(), stub.clone()],
        );
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [memory.clone(), tools];
        let all_records = [agent.clone(), stub.clone()];
        let texts = HashMap::from([
            (agent.path.clone(), fixture("zettel-agent.md")),
            (stub.path.clone(), fixture("zettel-stub.md")),
        ]);

        let rendered = render_track(
            &declaration,
            record_type,
            &memory,
            &texts,
            &tracks,
            &all_records,
        );
        assert_eq!(
            rendered,
            render_track(
                &declaration,
                record_type,
                &memory,
                &texts,
                &tracks,
                &all_records,
            )
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("[^memory-1]"));
        assert!(rendered.contains("[[sase_blog_zettel/memory#Idea]]"));
        assert!(rendered.contains("> *Not written yet*"));
        assert!(rendered.contains("## This heading stays inside the fence"));
        assert!(rendered.contains("The trailing anchor is removed."));
        check_golden("zettel-memory", &rendered);

        let raw = texts.get(&agent.path).unwrap();
        let without_empty_notes =
            crate::native::records::notes_section::strip_empty_notes_sections(
                raw,
            )
            .unwrap_or_else(|| raw.clone());
        let title = frontmatter_title(&without_empty_notes).unwrap();
        let tidied = crate::native::records::notes_section::strip_redundant_h1_for_album(
            &without_empty_notes,
            &title,
            Some("sase_blog_zettel"),
        )
        .after
        .unwrap_or(without_empty_notes);
        let mut tidied_texts = texts.clone();
        tidied_texts.insert(agent.path.clone(), tidied);
        assert_eq!(
            rendered,
            render_track(
                &declaration,
                record_type,
                &memory,
                &tidied_texts,
                &tracks,
                &all_records,
            )
        );
    }

    #[test]
    fn eat_track_matches_golden_with_meta_and_omits_own_group_breakdown() {
        let declaration = album(EAT_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let coffee = record(
            "eat/blue_bottle.md",
            "Blue Bottle Coffee",
            vec![
                ("status", scalar("liked")),
                ("category", scalar("coffee")),
                ("source", scalar("[[cafes/blue-bottle|Blue Bottle Coffee]]")),
                ("site", scalar("https://example.com/cafes/blue-bottle")),
                ("visited", scalar("2026-11-24")),
                ("price", scalar("12.5")),
            ],
            Some("2026-11-23"),
        );
        let liked =
            membership("status", "liked", "💚 Liked", &[coffee.clone()]);
        let not_liked = membership("status", "try", "🔖 To try", &[]);
        let tracks = [liked.clone(), not_liked];
        let texts =
            HashMap::from([(coffee.path.clone(), fixture("eat-source.md"))]);
        let rendered = render_track(
            &declaration,
            record_type,
            &liked,
            &texts,
            &tracks,
            std::slice::from_ref(&coffee),
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("> [!track] 1 restaurant\n"));
        assert!(rendered.contains(
            "> Every restaurant in [[eat|Eat]] whose Status is 💚 Liked.\n"
        ));
        assert!(!rendered.contains("💚 1 liked"));
        assert!(!rendered.contains("Hidden title"));
        assert!(!rendered.contains("old import dump"));
        assert!(rendered
            .contains("Source: [[cafes/blue-bottle|Blue Bottle Coffee]]"));
        assert!(rendered.contains(
            "Site: [example.com ↗](https://example.com/cafes/blue-bottle)"
        ));
        assert!(rendered.contains("Visited: 2026-11-24"));

        let (_, _, current_content) =
            trailer_content(&rendered).expect("rendered track trailer");
        let legacy_content = current_content.replace(
            "> [!track] 1 restaurant\n> Every restaurant in [[eat|Eat]] whose Status is 💚 Liked.\n",
            "> [!track] 1 restaurant Every restaurant in [[eat|Eat]]\n> whose Status is 💚 Liked.\n",
        );
        assert_ne!(legacy_content, current_content);
        let legacy = format!(
            "{legacy_content}<!-- bob:track v1 sha256:{} -->\n",
            link_blind_digest(&legacy_content)
        );
        assert_eq!(classify_track(Some(&legacy), &rendered), TrackState::Stale);
        check_golden("eat-liked", &rendered);
    }

    #[test]
    fn adventures_track_covers_list_meta_invalid_values_and_empty_single_ring()
    {
        let declaration = album(ADVENTURES_ALBUM, "adventures.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let dawn = record(
            "adventures/dawn.md",
            "Dawn Walk",
            vec![
                ("status", scalar("ready")),
                ("slot", list(&["morning", "evening"])),
                ("score", scalar("many")),
            ],
            Some("2026-12-01"),
        );
        let morning = membership(
            "slot",
            "morning",
            "🌅 Morning",
            std::slice::from_ref(&dawn),
        );
        let evening = membership("slot", "evening", "🌙 Evening", &[]);
        let tracks = [morning.clone(), evening];
        let texts = HashMap::from([(
            dawn.path.clone(),
            fixture("adventure-morning.md"),
        )]);
        let rendered = render_track(
            &declaration,
            record_type,
            &morning,
            &texts,
            &tracks,
            std::slice::from_ref(&dawn),
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("also 🌙 Evening"));
        assert!(rendered.contains("🎒 1 ready"));
        assert!(rendered.contains("⚠️ Score: many"));
        assert!(rendered.contains("### A Kept H1"));
        check_golden("adventures-morning", &rendered);

        let only = membership("season", "only", "☀️ Only", &[]);
        let one_ring = [only.clone()];
        let empty = render_track(
            &declaration,
            record_type,
            &only,
            &HashMap::new(),
            &one_ring,
            &[],
        );
        assert!(empty.contains("[[adventures|↑ Adventures]]"));
        assert!(empty.contains("No adventures yet"));
        assert!(empty.contains("Set `season: only`"));
        assert!(!empty.contains("<  >"));
    }

    #[test]
    fn large_track_with_eighty_eight_members_stays_compact() {
        let declaration = album(EAT_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let members = (0..88)
            .map(|index| {
                record(
                    &format!("eat/place-{index:02}.md"),
                    &format!("Place {index:02}"),
                    vec![
                        ("status", scalar("liked")),
                        ("category", scalar("coffee")),
                    ],
                    None,
                )
            })
            .collect::<Vec<_>>();
        let liked = membership("status", "liked", "💚 Liked", &members);
        let tracks =
            [liked.clone(), membership("status", "try", "🔖 To try", &[])];
        let rendered = render_track(
            &declaration,
            record_type,
            &liked,
            &HashMap::new(),
            &tracks,
            &members,
        );
        assert!(rendered.contains("> [!track] 88 restaurants"));
        assert!(rendered.len() < 40_000, "{} bytes", rendered.len());
    }

    const NESTED_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: Eat\n",
        "record:\n",
        "  noun: spot\n",
        "  label: Spot\n",
        "  plural: spots\n",
        "  fields:\n",
        "    section:\n",
        "      label: Section\n",
        "      values:\n",
        "        intro: Intro\n",
        "        what: What\n",
        "        macros: {label: Macros, parent: what}\n",
        "        tools: {label: Tools, parent: what}\n",
        "---\n",
    );

    fn nested_membership(
        declaration: &AlbumDeclaration,
        value: &str,
        direct: &[GroupingRecord],
        inclusive: &[GroupingRecord],
    ) -> TrackMembership {
        let record_type = declaration.record_type.as_ref().unwrap();
        let label =
            record_type
                .field("section")
                .and_then(|field| {
                    let crate::native::records::schema::FieldKind::Choices(
                        choices,
                    ) = &field.kind
                    else {
                        return None;
                    };
                    choices
                        .iter()
                        .find(|choice| choice.value == value)
                        .map(|choice| choice.label.clone())
                })
                .expect("choice label");
        TrackMembership {
            field: "section".to_owned(),
            value: value.to_owned(),
            label,
            members: inclusive.to_vec(),
            direct_members: direct.to_vec(),
        }
    }

    #[test]
    fn subtrack_frontmatter_alias_and_sibling_ring() {
        let declaration = album(NESTED_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let what_record =
            record("eat/a.md", "A", vec![("section", scalar("what"))], None);
        let macros_record =
            record("eat/b.md", "B", vec![("section", scalar("macros"))], None);
        let tools_record =
            record("eat/c.md", "C", vec![("section", scalar("tools"))], None);
        let what = nested_membership(
            &declaration,
            "what",
            std::slice::from_ref(&what_record),
            &[
                what_record.clone(),
                macros_record.clone(),
                tools_record.clone(),
            ],
        );
        let macros = nested_membership(
            &declaration,
            "macros",
            std::slice::from_ref(&macros_record),
            std::slice::from_ref(&macros_record),
        );
        let tools = nested_membership(
            &declaration,
            "tools",
            std::slice::from_ref(&tools_record),
            std::slice::from_ref(&tools_record),
        );
        let intro = nested_membership(&declaration, "intro", &[], &[]);
        let tracks = [intro, what.clone(), macros.clone(), tools.clone()];
        let all = [what_record.clone(), macros_record.clone(), tools_record];
        let texts = HashMap::new();

        // Leaf subtrack: parent link, track_parent, ancestor alias, ↑ parent.
        let rendered = render_track(
            &declaration,
            record_type,
            &macros,
            &texts,
            &tracks,
            &all,
        );
        assert_render_contract(&rendered);
        assert!(!rendered.contains("track_parent: macros"));
        assert!(rendered.contains("track_parent: what"));
        assert!(rendered.contains("parent: \"[[eat/tracks/section/what]]\""));
        assert!(rendered.contains("Eat · Section · What › Macros"));
        assert!(rendered.contains("[[eat/tracks/section/what|↑ What]]"));
        // Sibling ring stays under the same parent (macros ↔ tools).
        assert!(rendered.contains("eat/tracks/section/what/tools"));
        assert!(!rendered.contains("eat/tracks/section/intro"));

        // Parent page: album hub, chapter body, inclusive tally with split.
        let parent_rendered = render_track(
            &declaration,
            record_type,
            &what,
            &texts,
            &tracks,
            &all,
        );
        assert_render_contract(&parent_rendered);
        assert!(!parent_rendered.contains("track_parent:"));
        assert!(parent_rendered.contains("parent: \"[[eat]]\""));
        assert!(parent_rendered
            .contains("> [!track] 3 spots · 1 here, 2 in subtracks"));
        assert!(parent_rendered.contains("or nested under it."));
        assert!(parent_rendered.contains("## A"));
        assert!(parent_rendered.contains("## Macros"));
        assert!(parent_rendered.contains("### B"));
        assert!(parent_rendered.contains("## Tools"));
        assert!(parent_rendered.contains("### C"));
        assert!(parent_rendered
            .contains("[[eat/tracks/section/what/macros|↓ Section]]"));
        assert!(parent_rendered
            .contains("[[eat/tracks/section/what/tools|↓ Section]]"));
        // Sibling ring for the parent level (intro ↔ what).
        assert!(parent_rendered.contains("eat/tracks/section/intro"));
        // Assembled from source records: a fake child-track body is ignored.
        let mut poisoned = texts;
        poisoned.insert(
            "eat/tracks/section/what/macros.md".to_owned(),
            "POISON_CHILD_TRACK".to_owned(),
        );
        let poisoned_parent = render_track(
            &declaration,
            record_type,
            &what,
            &poisoned,
            &tracks,
            &all,
        );
        assert_eq!(parent_rendered, poisoned_parent);
        assert!(!parent_rendered.contains("POISON_CHILD_TRACK"));
    }

    const PILOT_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: SASE Blog Zettel\n",
        "walk_by: section\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    status: {values: {seed: '🌱 Seed'}}\n",
        "    section:\n",
        "      label: Section\n",
        "      values:\n",
        "        intro: 🪝 Intro\n",
        "        what: 🧱 What is SASE?\n",
        "        macros:\n",
        "          label: 📜 Prompt language (macros)\n",
        "          parent: what\n",
        "        tools:\n",
        "          label: 🛠️ Tools + Compute\n",
        "          parent: what\n",
        "        how: 🔍 How I use SASE\n",
        "    claim: {label: Claim}\n",
        "---\n",
    );

    fn outlined_tracks(
        declaration: &AlbumDeclaration,
        records: &[GroupingRecord],
    ) -> Vec<TrackMembership> {
        let field = declaration
            .record_type
            .as_ref()
            .unwrap()
            .field("section")
            .unwrap();
        let paths: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        super::super::project_track_membership(
            declaration,
            &[field],
            records,
            &paths,
        )
    }

    fn by_value<'a>(
        tracks: &'a [TrackMembership],
        value: &str,
    ) -> &'a TrackMembership {
        tracks.iter().find(|track| track.value == value).unwrap()
    }

    fn chapter_record_stems(rendered: &str, album: &str) -> Vec<String> {
        let prefix = format!("[[{album}/");
        rendered
            .lines()
            .filter_map(|line| {
                let rest = line.strip_prefix(&prefix)?;
                let (stem, tail) = rest.split_once('|')?;
                tail.starts_with("↗ ").then(|| stem.to_owned())
            })
            .collect()
    }

    #[test]
    fn chapter_what_and_macros_match_goldens() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let breadth = record(
            "sase_blog_zettel/breadth_and_depth.md",
            "Breadth and Depth",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("what")),
                (
                    "claim",
                    scalar("I have taken a breadth-first approach with SASE, covering the whole surface before deepening any one abstraction so the system stays inspectable."),
                ),
            ],
            Some("2026-11-14"),
        );
        let agent = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("macros")),
                (
                    "claim",
                    scalar("Agent control-flow should stay visible: each tool call is a choice the person can read, interrupt, or rerun."),
                ),
            ],
            Some("2026-11-15"),
        );
        let records = [breadth.clone(), agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let texts = HashMap::from([
            (
                breadth.path.clone(),
                concat!(
                    "---\n",
                    "title: Breadth and Depth\n",
                    "---\n",
                    "# Breadth and Depth\n",
                    "\n",
                    "## Notes\n",
                    "\n",
                    "Keep the surface wide.\n",
                )
                .to_owned(),
            ),
            (
                agent.path.clone(),
                concat!(
                    "---\n",
                    "title: Agent Control Flow\n",
                    "---\n",
                    "# Agent Control Flow\n",
                    "\n",
                    "## Notes\n",
                    "\n",
                    "Control-flow stays visible.\n",
                )
                .to_owned(),
            ),
        ]);

        let what = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts,
            &tracks,
            &records,
        );
        assert_render_contract(&what);
        assert!(what.contains("1 here, 1 in subtracks"));
        assert!(what.contains("or nested under it."));
        assert!(what.contains("## Breadth and Depth"));
        assert!(what.contains("## 📜 Prompt language (macros)"));
        assert!(what.contains("### Agent Control Flow"));
        assert!(what.contains("#### Notes"));
        assert!(what.contains(
            "[[sase_blog_zettel/tracks/section/what/macros|↓ Section]]"
        ));
        assert!(what.contains("[[sase_blog_zettel/tracks/section/what/tools|↓ Section]] · No zettels yet"));
        assert!(!what.contains("Set `section: what`"));
        check_golden("chapter-what", &what);

        let macros = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "macros"),
            &texts,
            &tracks,
            &records,
        );
        assert_render_contract(&macros);
        assert!(macros.contains("track_parent: what"));
        assert!(macros.contains("## Agent Control Flow"));
        assert!(!macros.contains("or nested under it."));
        assert!(!macros.contains("↓ Section"));
        check_golden("chapter-macros", &macros);
    }

    #[test]
    fn chapter_all_empty_parent_keeps_teaching_and_stubs() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let tracks = outlined_tracks(&declaration, &[]);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &HashMap::new(),
            &tracks,
            &[],
        );
        assert!(rendered.contains("> [!track] No zettels yet\n"));
        assert!(rendered.contains("or nested under it lands here."));
        assert!(rendered.contains("Set `section: what`"));
        assert!(rendered.contains("## 📜 Prompt language (macros)"));
        assert!(rendered.contains("[[sase_blog_zettel/tracks/section/what/macros|↓ Section]] · No zettels yet"));
        assert!(rendered.contains("## 🛠️ Tools + Compute"));
        assert!(!rendered.contains("Set `section: macros`"));
    }

    #[test]
    fn chapter_all_in_subtracks_omits_teaching() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let agent = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![("status", scalar("seed")), ("section", scalar("macros"))],
            Some("2026-11-15"),
        );
        let records = [agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        assert!(rendered.contains("all in subtracks"));
        assert!(rendered.contains("or nested under it."));
        assert!(!rendered.contains("lands here."));
        assert!(!rendered.contains("\n## Agent Control Flow"));
        assert!(rendered.contains("\n### Agent Control Flow"));
    }

    /// Only for albums without a `prose:` block. A prose album's chapters
    /// follow its story, while its walk stays put: `tests/cli/albums_story.rs`.
    #[test]
    fn unbound_chapter_order_matches_walk_subtree() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let field = record_type.field("section").unwrap();
        let what_b = record(
            "sase_blog_zettel/zeta.md",
            "Zeta",
            vec![("section", scalar("what"))],
            None,
        );
        let what_a = record(
            "sase_blog_zettel/alpha.md",
            "Alpha",
            vec![("section", scalar("what"))],
            None,
        );
        let macros_b = record(
            "sase_blog_zettel/macros_b.md",
            "Macros B",
            vec![("section", scalar("macros"))],
            None,
        );
        let macros_a = record(
            "sase_blog_zettel/macros_a.md",
            "Macros A",
            vec![("section", scalar("macros"))],
            None,
        );
        let records = [
            what_b.clone(),
            macros_b.clone(),
            what_a.clone(),
            macros_a.clone(),
        ];
        let outline = declaration.effective_outline("section");
        let walk = crate::native::albums::walk::project_walk_with_outline(
            &records,
            Some(field),
            outline,
        );
        let walk_paths: Vec<String> = walk
            .slots
            .iter()
            .map(|slot| slot.member.path.clone())
            .collect();
        let tracks = super::super::project_track_membership(
            &declaration,
            &[field],
            &records,
            &walk_paths,
        );
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        let chapter = chapter_record_stems(&rendered, "sase_blog_zettel");
        let subtree: Vec<String> = walk
            .slots
            .iter()
            .filter(|slot| {
                by_value(&tracks, "what")
                    .members
                    .iter()
                    .any(|member| member.path == slot.member.path)
            })
            .map(|slot| slot.member.stem.clone())
            .collect();
        assert_eq!(chapter, subtree);
        assert_eq!(chapter, ["alpha", "zeta", "macros_a", "macros_b"]);
    }

    #[test]
    fn edited_child_track_file_does_not_change_parent() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let breadth = record(
            "sase_blog_zettel/breadth_and_depth.md",
            "Breadth and Depth",
            vec![("status", scalar("seed")), ("section", scalar("what"))],
            Some("2026-11-14"),
        );
        let agent = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![("status", scalar("seed")), ("section", scalar("macros"))],
            Some("2026-11-15"),
        );
        let records = [breadth.clone(), agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let texts = HashMap::from([
            (
                breadth.path.clone(),
                "---\ntitle: Breadth and Depth\n---\n# Breadth and Depth\n"
                    .to_owned(),
            ),
            (
                agent.path.clone(),
                "---\ntitle: Agent Control Flow\n---\n# Agent Control Flow\n\nFROM SOURCE RECORD\n"
                    .to_owned(),
            ),
        ]);
        let parent = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts,
            &tracks,
            &records,
        );
        let mut texts_with_child_file = texts.clone();
        texts_with_child_file.insert(
            "sase_blog_zettel/tracks/section/what/macros.md".to_owned(),
            concat!(
                "---\ntitle: edited child\n---\n",
                "# HAND-EDITED CHILD FILE\n\n",
                "This string must never appear on the parent chapter.\n",
            )
            .to_owned(),
        );
        let parent_after = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts_with_child_file,
            &tracks,
            &records,
        );
        assert_eq!(parent, parent_after);
        assert!(!parent.contains("HAND-EDITED CHILD FILE"));
        assert!(parent.contains("### Agent Control Flow"));
        assert!(parent.contains("FROM SOURCE RECORD"));
    }

    #[test]
    fn chapter_render_is_structurally_tidy_invariant() {
        let declaration = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let agent = record(
            "sase_blog_zettel/memory.md",
            "The Agent CLI",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("macros")),
                (
                    "claim",
                    scalar("Bob works best when a clear agent interface keeps tool use direct and inspectable, while still leaving every important choice visible to the person working."),
                ),
            ],
            Some("2026-11-17"),
        );
        let what = record(
            "sase_blog_zettel/breadth.md",
            "Breadth",
            vec![("status", scalar("seed")), ("section", scalar("what"))],
            Some("2026-11-14"),
        );
        let records = [what.clone(), agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let texts = HashMap::from([
            (agent.path.clone(), fixture("zettel-agent.md")),
            (
                what.path.clone(),
                "---\ntitle: Breadth\n---\n# Breadth\n\n## Notes\n".to_owned(),
            ),
        ]);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts,
            &tracks,
            &records,
        );
        let raw = texts.get(&agent.path).unwrap();
        let without_empty_notes =
            crate::native::records::notes_section::strip_empty_notes_sections(
                raw,
            )
            .unwrap_or_else(|| raw.clone());
        let title = frontmatter_title(&without_empty_notes).unwrap();
        let tidied = crate::native::records::notes_section::strip_redundant_h1_for_album(
            &without_empty_notes,
            &title,
            Some("sase_blog_zettel"),
        )
        .after
        .unwrap_or(without_empty_notes);
        let mut tidied_texts = texts.clone();
        tidied_texts.insert(agent.path.clone(), tidied);
        assert_eq!(
            rendered,
            render_track(
                &declaration,
                record_type,
                by_value(&tracks, "what"),
                &tidied_texts,
                &tracks,
                &records,
            )
        );
    }

    #[test]
    fn chapter_depth6_clamps_every_heading() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Nested\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      values:\n",
            "        a: A\n",
            "        b: {label: B, parent: a}\n",
            "        c: {label: C, parent: b}\n",
            "        d: {label: D, parent: c}\n",
            "        e: {label: E, parent: d}\n",
            "        f: {label: F, parent: e}\n",
            "        g: {label: G, parent: f}\n",
            "---\n",
        );
        let declaration = album(yaml, "nested.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let field = record_type.field("section").unwrap();
        let own = record(
            "nested/own.md",
            "Own",
            vec![("section", scalar("a"))],
            None,
        );
        let deep = record(
            "nested/deep.md",
            "Deep",
            vec![("section", scalar("g"))],
            None,
        );
        let records = [own.clone(), deep.clone()];
        let paths: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let tracks = super::super::project_track_membership(
            &declaration,
            &[field],
            &records,
            &paths,
        );
        let body = concat!(
            "# H1\n",
            "## H2\n",
            "### H3\n",
            "#### H4\n",
            "##### H5\n",
            "###### H6\n",
        );
        let texts = HashMap::from([
            (own.path.clone(), format!("---\ntitle: Own\n---\n{body}")),
            (deep.path.clone(), format!("---\ntitle: Deep\n---\n{body}")),
        ]);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "a"),
            &texts,
            &tracks,
            &records,
        );
        assert_render_contract(&rendered);
        // Section k=1..5: H2..H6; k=6 (G) clamps to a bold paragraph.
        assert!(rendered.contains("## B\n"));
        assert!(rendered.contains("### C\n"));
        assert!(rendered.contains("#### D\n"));
        assert!(rendered.contains("##### E\n"));
        assert!(rendered.contains("###### F\n"));
        assert!(rendered.contains("**G**"));
        assert!(!rendered.contains("####### "));
        // Record heading at k=0 is H2; at k=6 it clamps.
        assert!(rendered.contains("## Own\n"));
        assert!(rendered.contains("**Deep**"));
        // Own-record body (k=0): H1/H2→H3, H5→H6, H6→bold.
        let own_idx = rendered.find("## Own\n").unwrap();
        let g_idx = rendered.find("**G**").unwrap();
        let own_block = &rendered[own_idx..g_idx];
        assert!(own_block.contains("### H1"));
        assert!(own_block.contains("### H2"));
        assert!(own_block.contains("#### H3"));
        assert!(own_block.contains("##### H4"));
        assert!(own_block.contains("###### H5"));
        assert!(own_block.contains("**H6**"));
        // Deep record body (k=6): every body heading clamps to bold.
        let deep_block = &rendered[g_idx..];
        assert!(deep_block.contains("**H1**"));
        assert!(deep_block.contains("**H2**"));
        assert!(deep_block.contains("**H6**"));
        assert!(!deep_block.contains("### H1"));
    }

    #[test]
    fn demoted_heading_offset_matches_depth_table() {
        assert_eq!(demoted_heading(1, "T", 0), "### T");
        assert_eq!(demoted_heading(2, "T", 0), "### T");
        assert_eq!(demoted_heading(5, "T", 0), "###### T");
        assert_eq!(demoted_heading(6, "T", 0), "**T**");
        assert_eq!(demoted_heading(2, "T", 1), "#### T");
        assert_eq!(demoted_heading(2, "T", 3), "###### T");
        assert_eq!(demoted_heading(2, "T", 4), "**T**");
        assert_eq!(heading_at(2, "Section"), "## Section");
        assert_eq!(heading_at(6, "Cap"), "###### Cap");
        assert_eq!(heading_at(7, "Past"), "**Past**");
    }

    const DESCRIBED_ZETTEL_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: SASE Blog Zettel\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    status: {values: {seed: '🌱 Seed', done: '✅ Done'}}\n",
        "    section:\n",
        "      label: Section\n",
        "      values:\n",
        "        memory: {label: '🧠 Memory', description: 'How agents remember: memory webs for glossary and decisions.'}\n",
        "        tools: '🛠️ Tools'\n",
        "    claim: {label: Claim}\n",
        "---\n",
    );

    #[test]
    fn described_flat_track_has_summary_and_callout_lede() {
        let declaration = album(DESCRIBED_ZETTEL_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let agent = record(
            "sase_blog_zettel/memory.md",
            "The Agent CLI",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("memory")),
                ("claim", scalar("A claim.")),
            ],
            Some("2026-11-17"),
        );
        let memory = membership(
            "section",
            "memory",
            "🧠 Memory",
            std::slice::from_ref(&agent),
        );
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [memory.clone(), tools.clone()];
        let texts = HashMap::from([(
            agent.path.clone(),
            "---\ntitle: The Agent CLI\n---\n# The Agent CLI\n\n## Notes\n\nBody.\n"
                .to_owned(),
        )]);
        let rendered = render_track(
            &declaration,
            record_type,
            &memory,
            &texts,
            &tracks,
            std::slice::from_ref(&agent),
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("summary:"));
        assert!(rendered.contains(
            "How agents remember: memory webs for glossary and decisions."
        ));
        assert!(rendered.contains(
            "> [!track] 1 zettel · 🌱 1 seed _How agents remember: memory webs for glossary and decisions._\n>\n"
        ));
        assert!(rendered.contains(
            "> Every zettel in [[sase_blog_zettel|SASE Blog Zettel]] whose Section is 🧠 Memory.\n"
        ));
        // Second render is a no-op.
        assert_eq!(
            rendered,
            render_track(
                &declaration,
                record_type,
                &memory,
                &texts,
                &tracks,
                std::slice::from_ref(&agent),
            )
        );
    }

    #[test]
    fn described_empty_track_keeps_lede_and_teaching() {
        let declaration = album(DESCRIBED_ZETTEL_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let memory = membership("section", "memory", "🧠 Memory", &[]);
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [memory.clone(), tools.clone()];
        let rendered = render_track(
            &declaration,
            record_type,
            &memory,
            &HashMap::new(),
            &tracks,
            &[],
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("summary:"));
        assert!(rendered.contains("How agents remember:"));
        assert!(rendered
            .contains("> [!track] No zettels yet _How agents remember:"));
        assert!(rendered.contains("Set `section: memory`"));
    }

    #[test]
    fn undescribed_sibling_track_ignores_described_choice() {
        let declaration = album(DESCRIBED_ZETTEL_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let plain = album(ZETTEL_ALBUM, "sase_blog_zettel.md");
        let plain_type = plain.record_type.as_ref().unwrap();
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [
            membership("section", "memory", "🧠 Memory", &[]),
            tools.clone(),
        ];
        let described = render_track(
            &declaration,
            record_type,
            &tools,
            &HashMap::new(),
            &tracks,
            &[],
        );
        let plain_tracks = [
            membership("section", "memory", "🧠 Memory", &[]),
            membership("section", "tools", "🛠️ Tools", &[]),
        ];
        let undescribed = render_track(
            &plain,
            plain_type,
            &plain_tracks[1],
            &HashMap::new(),
            &plain_tracks,
            &[],
        );
        assert_eq!(described, undescribed);
        assert!(!described.contains("summary:"));
        assert!(!described.contains("_How agents remember"));
    }

    #[test]
    fn field_description_does_not_change_stored_track_bytes() {
        let plain = album(ZETTEL_ALBUM, "sase_blog_zettel.md");
        let described_text = ZETTEL_ALBUM.replace(
            "    claim: {label: Claim}\n",
            "    claim: {label: Claim, description: State one claim in your own words.}\n",
        );
        let described = album(&described_text, "sase_blog_zettel.md");
        let plain_type = plain.record_type.as_ref().unwrap();
        let described_type = described.record_type.as_ref().unwrap();
        let track = membership("section", "memory", "🧠 Memory", &[]);
        let tracks = [track.clone()];
        let plain_bytes = render_track(
            &plain,
            plain_type,
            &track,
            &HashMap::new(),
            &tracks,
            &[],
        );
        let described_bytes = render_track(
            &described,
            described_type,
            &track,
            &HashMap::new(),
            &tracks,
            &[],
        );
        assert_eq!(described_bytes, plain_bytes);
    }

    #[test]
    fn invalid_description_renders_byte_identical_to_undescribed() {
        let invalid = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: SASE Blog Zettel\n",
            "record:\n",
            "  noun: zettel\n",
            "  label: Zettel\n",
            "  plural: zettels\n",
            "  fields:\n",
            "    status: {values: {seed: '🌱 Seed'}}\n",
            "    section:\n",
            "      label: Section\n",
            "      values:\n",
            "        memory: {label: '🧠 Memory', description: 42}\n",
            "        tools: '🛠️ Tools'\n",
            "    claim: {label: Claim}\n",
            "---\n",
        );
        let declaration = album(invalid, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let memory = membership("section", "memory", "🧠 Memory", &[]);
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [memory.clone(), tools.clone()];
        let rendered = render_track(
            &declaration,
            record_type,
            &memory,
            &HashMap::new(),
            &tracks,
            &[],
        );
        let plain = album(ZETTEL_ALBUM, "sase_blog_zettel.md");
        let plain_type = plain.record_type.as_ref().unwrap();
        let plain_tracks = [
            membership("section", "memory", "🧠 Memory", &[]),
            membership("section", "tools", "🛠️ Tools", &[]),
        ];
        let expected = render_track(
            &plain,
            plain_type,
            &plain_tracks[0],
            &HashMap::new(),
            &plain_tracks,
            &[],
        );
        assert_eq!(rendered, expected);
        assert!(!rendered.contains("summary:"));
    }

    #[test]
    fn hostile_description_stays_inert_on_track_page() {
        let hostile = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: SASE Blog Zettel\n",
            "record:\n",
            "  noun: zettel\n",
            "  label: Zettel\n",
            "  plural: zettels\n",
            "  fields:\n",
            "    status: {values: {seed: '🌱 Seed'}}\n",
            "    section:\n",
            "      label: Section\n",
            "      values:\n",
            "        memory: {label: '🧠 Memory', description: 'Stars * plus [[link]] plus #tag plus a|pipe plus <b>.'}\n",
            "        tools: '🛠️ Tools'\n",
            "    claim: {label: Claim}\n",
            "---\n",
        );
        let declaration = album(hostile, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let memory = membership("section", "memory", "🧠 Memory", &[]);
        let tools = membership("section", "tools", "🛠️ Tools", &[]);
        let tracks = [memory.clone(), tools.clone()];
        let rendered = render_track(
            &declaration,
            record_type,
            &memory,
            &HashMap::new(),
            &tracks,
            &[],
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("\\*"));
        assert!(rendered.contains("\\[\\[link\\]\\]"));
        assert!(rendered.contains("\\#tag"));
        assert!(rendered.contains("\\|"));
        assert!(rendered.contains("\\<b\\>"));
    }

    #[test]
    fn described_list_field_track_has_summary_and_lede() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Adventures\n",
            "record:\n",
            "  noun: adventure\n",
            "  label: Adventure\n",
            "  plural: adventures\n",
            "  fields:\n",
            "    status: {values: {ready: '🎒 Ready'}}\n",
            "    slot:\n",
            "      label: Slot\n",
            "      list: true\n",
            "      values:\n",
            "        morning: {label: '🌅 Morning', description: 'Fits the short morning slot before the day gets going.'}\n",
            "        evening: '🌙 Evening'\n",
            "---\n",
        );
        let declaration = album(yaml, "adventures.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let dawn = record(
            "adventures/dawn.md",
            "Dawn Walk",
            vec![("status", scalar("ready")), ("slot", list(&["morning"]))],
            None,
        );
        let morning = membership(
            "slot",
            "morning",
            "🌅 Morning",
            std::slice::from_ref(&dawn),
        );
        let evening = membership("slot", "evening", "🌙 Evening", &[]);
        let tracks = [morning.clone(), evening];
        let rendered = render_track(
            &declaration,
            record_type,
            &morning,
            &HashMap::new(),
            &tracks,
            std::slice::from_ref(&dawn),
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("summary:"));
        assert!(rendered.contains("Fits the short morning slot"));
        assert!(rendered.contains("> [!track] 1 adventure"));
        assert!(rendered.contains("_Fits the short morning slot"));
        assert!(rendered.contains("includes 🌅 Morning"));
    }

    const DESCRIBED_PILOT_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: SASE Blog Zettel\n",
        "walk_by: section\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    status: {values: {seed: '🌱 Seed'}}\n",
        "    section:\n",
        "      label: Section\n",
        "      values:\n",
        "        intro: 🪝 Intro\n",
        "        what: 🧱 What is SASE?\n",
        "        macros:\n",
        "          label: 📜 Prompt language (macros)\n",
        "          parent: what\n",
        "          description: 'Prompts as a language: macros, alternations, waits, and deterministic control flow.'\n",
        "        tools:\n",
        "          label: 🛠️ Tools + Compute\n",
        "          parent: what\n",
        "        how: 🔍 How I use SASE\n",
        "    claim: {label: Claim}\n",
        "---\n",
    );

    #[test]
    fn described_chapter_mixes_described_and_undescribed_sections() {
        let declaration = album(DESCRIBED_PILOT_ALBUM, "sase_blog_zettel.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let breadth = record(
            "sase_blog_zettel/breadth_and_depth.md",
            "Breadth and Depth",
            vec![("status", scalar("seed")), ("section", scalar("what"))],
            Some("2026-11-14"),
        );
        let agent = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![("status", scalar("seed")), ("section", scalar("macros"))],
            Some("2026-11-15"),
        );
        let records = [breadth.clone(), agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let what = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        assert_render_contract(&what);
        assert!(what.contains(
            "*Prompts as a language: macros, alternations, waits, and deterministic control flow.*"
        ));
        let macros_idx = what
            .find("[[sase_blog_zettel/tracks/section/what/macros|↓ Section]]")
            .expect("macros section");
        let tools_idx = what
            .find("[[sase_blog_zettel/tracks/section/what/tools|↓ Section]]")
            .expect("tools section");
        let macros_tail = &what[macros_idx..tools_idx];
        assert!(macros_tail.contains("*Prompts as a language:"));
        let tools_tail = &what[tools_idx..];
        let tools_lede_end = tools_tail
            .find("## ")
            .map_or(tools_tail.len(), |index| index);
        assert!(!tools_tail[..tools_lede_end].contains("*🛠️"));
        // An empty described child still carries its lede.
        let empty_tracks = outlined_tracks(&declaration, &[]);
        let empty_what = render_track(
            &declaration,
            record_type,
            by_value(&empty_tracks, "what"),
            &HashMap::new(),
            &empty_tracks,
            &[],
        );
        assert!(empty_what.contains("*Prompts as a language:"));
    }

    const NUMBERED_PILOT_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "title: SASE Blog Zettel\n",
        "walk_by: section\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    status: {values: {seed: '🌱 Seed'}}\n",
        "    section:\n",
        "      label: Section\n",
        "      numbered: true\n",
        "      values:\n",
        "        intro: 🪝 Intro\n",
        "        what: 🧱 What is SASE?\n",
        "        macros:\n",
        "          label: 📜 Prompt language (macros)\n",
        "          parent: what\n",
        "        tools:\n",
        "          label: 🛠️ Tools + Compute\n",
        "          parent: what\n",
        "        how: 🔍 How I use SASE\n",
        "    claim: {label: Claim}\n",
        "---\n",
    );

    fn numbered_declaration() -> AlbumDeclaration {
        album(NUMBERED_PILOT_ALBUM, "sase_blog_zettel.md")
    }

    #[test]
    fn numbered_chapter_and_leaf_match_numbered_goldens() {
        let declaration = numbered_declaration();
        let record_type = declaration.record_type.as_ref().unwrap();
        assert!(record_type.field("section").unwrap().is_numbered());
        let breadth = record(
            "sase_blog_zettel/breadth_and_depth.md",
            "Breadth and Depth",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("what")),
                (
                    "claim",
                    scalar("I have taken a breadth-first approach with SASE, covering the whole surface before deepening any one abstraction so the system stays inspectable."),
                ),
            ],
            Some("2026-11-14"),
        );
        let agent = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![
                ("status", scalar("seed")),
                ("section", scalar("macros")),
                (
                    "claim",
                    scalar("Agent control-flow should stay visible: each tool call is a choice the person can read, interrupt, or rerun."),
                ),
            ],
            Some("2026-11-15"),
        );
        let records = [breadth.clone(), agent.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let texts = HashMap::from([
            (
                breadth.path.clone(),
                concat!(
                    "---\n",
                    "title: Breadth and Depth\n",
                    "---\n",
                    "# Breadth and Depth\n",
                    "\n",
                    "## Notes\n",
                    "\n",
                    "Keep the surface wide.\n",
                )
                .to_owned(),
            ),
            (
                agent.path.clone(),
                concat!(
                    "---\n",
                    "title: Agent Control Flow\n",
                    "---\n",
                    "# Agent Control Flow\n",
                    "\n",
                    "## Notes\n",
                    "\n",
                    "Control-flow stays visible.\n",
                )
                .to_owned(),
            ),
        ]);
        let what = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts,
            &tracks,
            &records,
        );
        assert_render_contract(&what);
        assert!(what.contains("section_numbers: true\n"), "{what}");
        // Own records and sections share one page-local counter.
        assert!(what.contains("\n## 1. Breadth and Depth\n"), "{what}");
        assert!(
            what.contains("\n## 2. 📜 Prompt language (macros)\n"),
            "{what}"
        );
        assert!(what.contains("\n### 2.1 Agent Control Flow\n"), "{what}");
        assert!(what.contains("\n#### Notes\n"), "{what}");
        // Empty stub keeps its slot.
        assert!(what.contains("\n## 3. 🛠️ Tools + Compute\n"), "{what}");
        check_golden("chapter-what-numbered", &what);
        let macros = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "macros"),
            &texts,
            &tracks,
            &records,
        );
        assert_render_contract(&macros);
        assert!(macros.contains("section_numbers: true\n"), "{macros}");
        assert!(macros.contains("\n## 1. Agent Control Flow\n"), "{macros}");
        assert!(macros.contains("\n### Notes\n"), "{macros}");
        check_golden("chapter-macros-numbered", &macros);
        // Unnumbered twin stays byte-identical: no gate, no numbers.
        let plain = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let plain_type = plain.record_type.as_ref().unwrap();
        assert!(!plain_type.field("section").unwrap().is_numbered());
        let plain_tracks = outlined_tracks(&plain, &records);
        let plain_what = render_track(
            &plain,
            plain_type,
            by_value(&plain_tracks, "what"),
            &texts,
            &plain_tracks,
            &records,
        );
        assert!(!plain_what.contains("section_numbers:"), "{plain_what}");
        assert!(plain_what.contains("\n## Breadth and Depth\n"));
        assert!(plain_what.contains("\n## 📜 Prompt language (macros)\n"));
        assert!(!plain_what.contains("## 1."), "{plain_what}");
    }

    #[test]
    fn numbered_leaf_numbers_each_record_and_keeps_body_bare() {
        let declaration = numbered_declaration();
        let record_type = declaration.record_type.as_ref().unwrap();
        let first = record(
            "sase_blog_zettel/b.md",
            "Beta",
            vec![("status", scalar("seed")), ("section", scalar("how"))],
            None,
        );
        let second = record(
            "sase_blog_zettel/a.md",
            "Alpha",
            vec![("status", scalar("seed")), ("section", scalar("how"))],
            None,
        );
        let tracks =
            outlined_tracks(&declaration, &[first.clone(), second.clone()]);
        let how = by_value(&tracks, "how").clone();
        let rendered = render_track(
            &declaration,
            record_type,
            &how,
            &HashMap::from([
                (
                    first.path.clone(),
                    "---\ntitle: Beta\n---\n# Beta\n\n## Notes\n\nBody.\n"
                        .to_owned(),
                ),
                (
                    second.path.clone(),
                    "---\ntitle: Alpha\n---\n# Alpha\n\n## Notes\n\nBody.\n"
                        .to_owned(),
                ),
            ]),
            &tracks,
            &[first, second],
        );
        assert!(rendered.contains("section_numbers: true\n"), "{rendered}");
        // Walk order decides document order; both records number as depth-1.
        assert!(rendered.contains("\n## 1. "), "{rendered}");
        assert!(rendered.contains("\n## 2. "), "{rendered}");
        assert!(rendered.contains("\n### Notes\n"), "{rendered}");
        assert!(!rendered.contains("**Notes**"), "{rendered}");
    }

    #[test]
    fn numbered_parent_shares_counter_between_records_and_grandchildren() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Nested\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      numbered: true\n",
            "      values:\n",
            "        a: A\n",
            "        b: {label: B, parent: a}\n",
            "        c: {label: C, parent: b}\n",
            "---\n",
        );
        let declaration = album(yaml, "nested.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let b_record =
            record("nested/b.md", "Bee", vec![("section", scalar("b"))], None);
        let b_two = record(
            "nested/b2.md",
            "Bee Two",
            vec![("section", scalar("b"))],
            None,
        );
        let records = [b_record.clone(), b_two.clone()];
        let paths: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let tracks = super::super::project_track_membership(
            &declaration,
            &[record_type.field("section").unwrap()],
            &records,
            &paths,
        );
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "a"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        // With no own records, the all-in-subtracks page still starts at 1.;
        // B's records share depth-2 with no grandchildren yet.
        assert!(rendered.contains("\n## 1. B\n"), "{rendered}");
        assert!(rendered.contains("\n### 1.1 "), "{rendered}");
        assert!(rendered.contains("\n### 1.2 "), "{rendered}");
        assert!(!rendered.contains("## 1. Bee"), "{rendered}");
    }

    #[test]
    fn numbered_parent_numbers_own_records_before_sections() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Nested\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      numbered: true\n",
            "      values:\n",
            "        a: A\n",
            "        b: {label: B, parent: a}\n",
            "        c: {label: C, parent: b}\n",
            "        d: {label: D, parent: a}\n",
            "---\n",
        );
        let declaration = album(yaml, "nested.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let own_one = record(
            "nested/own-one.md",
            "Own One",
            vec![("section", scalar("a"))],
            None,
        );
        let own_two = record(
            "nested/own-two.md",
            "Own Two",
            vec![("section", scalar("a"))],
            None,
        );
        let child_record = record(
            "nested/child.md",
            "Child Record",
            vec![("section", scalar("b"))],
            None,
        );
        let grandchild_record = record(
            "nested/grandchild.md",
            "Grandchild Record",
            vec![("section", scalar("c"))],
            None,
        );
        let records = [own_one, own_two, child_record, grandchild_record];
        let paths: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let tracks = super::super::project_track_membership(
            &declaration,
            &[record_type.field("section").unwrap()],
            &records,
            &paths,
        );
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "a"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        assert!(rendered.contains("\n## 1. Own One\n"), "{rendered}");
        assert!(rendered.contains("\n## 2. Own Two\n"), "{rendered}");
        assert!(rendered.contains("\n## 3. B\n"), "{rendered}");
        assert!(rendered.contains("\n### 3.1 Child Record\n"), "{rendered}");
        assert!(rendered.contains("\n### 3.2 C\n"), "{rendered}");
        assert!(
            rendered.contains("\n#### 3.2.1 Grandchild Record\n"),
            "{rendered}"
        );
        assert!(rendered.contains("\n## 4. D\n"), "{rendered}");
    }

    #[test]
    fn numbered_empty_track_has_gate_but_no_numbers() {
        let declaration = numbered_declaration();
        let record_type = declaration.record_type.as_ref().unwrap();
        let tracks = outlined_tracks(&declaration, &[]);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &HashMap::new(),
            &tracks,
            &[],
        );
        assert_render_contract(&rendered);
        assert!(rendered.contains("section_numbers: true\n"), "{rendered}");
        assert!(
            rendered.contains("## 1. 📜 Prompt language (macros)"),
            "{rendered}"
        );
        assert!(rendered.contains("## 2. 🛠️ Tools + Compute"), "{rendered}");
        assert!(!rendered.contains("### 1."), "{rendered}");
    }

    #[test]
    fn numbered_titles_escape_tokens_but_leave_bare_numbers() {
        use crate::native::markdown::section_number::{
            escape_leading_section_number, strip_section_number,
        };
        for bare in [
            "9",
            "30 Burger",
            "787 Coffee",
            "2024 taxes",
            "1950s originals",
        ] {
            assert_eq!(escape_leading_section_number(bare), bare, "{bare}");
            assert_eq!(strip_section_number(bare).token, None, "{bare}");
        }
        for source in ["1. Introduction", "1.5 million users", "3. Title"] {
            let escaped = escape_leading_section_number(source).into_owned();
            assert!(escaped.contains("\\."), "{source} -> {escaped}");
            let stripped = strip_section_number(&escaped);
            assert_eq!(stripped.token, None, "{source}");
            let unescaped = escaped.replacen("\\.", ".", 1);
            assert_eq!(unescaped, source, "{source}");
            let roundtrip = strip_section_number(source);
            assert!(roundtrip.token.is_some(), "{source}");
            assert_eq!(
                strip_section_number(&unescaped).token,
                roundtrip.token,
                "{source}"
            );
        }
        // Renderer escapes token-shaped outline titles on numbered pages.
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Escape\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      numbered: true\n",
            "      values:\n",
            "        only: Only\n",
            "---\n",
        );
        let declaration = album(yaml, "escape.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let token = record(
            "escape/one.md",
            "1. Introduction",
            vec![("section", scalar("only"))],
            None,
        );
        let bare = record(
            "escape/two.md",
            "30 Burger",
            vec![("section", scalar("only"))],
            None,
        );
        let tracks =
            outlined_tracks(&declaration, &[token.clone(), bare.clone()]);
        let only = by_value(&tracks, "only").clone();
        let rendered = render_track(
            &declaration,
            record_type,
            &only,
            &HashMap::new(),
            &tracks,
            &[token, bare],
        );
        assert!(rendered.contains("1\\. Introduction"), "{rendered}");
        assert!(rendered.contains("## 2. 30 Burger"), "{rendered}");
        assert!(!rendered.contains("## 2. 30\\. Burger"), "{rendered}");
    }

    #[test]
    fn numbered_duplicate_titles_each_take_a_slot() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Dupes\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      numbered: true\n",
            "      values:\n",
            "        only: Only\n",
            "---\n",
        );
        let declaration = album(yaml, "dupes.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let first = record(
            "dupes/a.md",
            "Same",
            vec![("section", scalar("only"))],
            None,
        );
        let second = record(
            "dupes/b.md",
            "Same",
            vec![("section", scalar("only"))],
            None,
        );
        let tracks =
            outlined_tracks(&declaration, &[first.clone(), second.clone()]);
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "only"),
            &HashMap::new(),
            &tracks,
            &[first, second],
        );
        assert!(rendered.contains("\n## 1. Same\n"), "{rendered}");
        assert!(rendered.contains("\n## 2. Same\n"), "{rendered}");
    }

    #[test]
    fn numbered_depth6_bold_fallback_consumes_nothing() {
        let yaml = concat!(
            "---\n",
            "type: [[album]]\n",
            "title: Nested\n",
            "record:\n",
            "  noun: note\n",
            "  label: Note\n",
            "  plural: notes\n",
            "  fields:\n",
            "    section:\n",
            "      label: Section\n",
            "      numbered: true\n",
            "      values:\n",
            "        a: A\n",
            "        b: {label: B, parent: a}\n",
            "        c: {label: C, parent: b}\n",
            "        d: {label: D, parent: c}\n",
            "        e: {label: E, parent: d}\n",
            "        f: {label: F, parent: e}\n",
            "        g: {label: G, parent: f}\n",
            "---\n",
        );
        let declaration = album(yaml, "nested.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let own = record(
            "nested/own.md",
            "Own",
            vec![("section", scalar("a"))],
            None,
        );
        let deep = record(
            "nested/deep.md",
            "Deep",
            vec![("section", scalar("g"))],
            None,
        );
        let records = [own.clone(), deep.clone()];
        let paths: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let tracks = super::super::project_track_membership(
            &declaration,
            &[record_type.field("section").unwrap()],
            &records,
            &paths,
        );
        let rendered = render_track(
            &declaration,
            record_type,
            by_value(&tracks, "a"),
            &HashMap::new(),
            &tracks,
            &records,
        );
        assert!(rendered.contains("section_numbers: true\n"), "{rendered}");
        assert!(rendered.contains("## 1. Own\n"), "{rendered}");
        assert!(rendered.contains("## 2. B\n"), "{rendered}");
        assert!(rendered.contains("**G**"), "{rendered}");
        assert!(!rendered.contains("#######"), "{rendered}");
        // Bold fallback carries no number.
        for line in rendered.lines() {
            if line.starts_with("**") && line.ends_with("**") {
                assert!(
                    !line.starts_with("**1."),
                    "bold fallback must stay unnumbered: {line}"
                );
            }
        }
    }

    #[test]
    fn numbered_render_is_stable_and_classifies_unnumbered_stale() {
        let plain = album(PILOT_ALBUM, "sase_blog_zettel.md");
        let plain_type = plain.record_type.as_ref().unwrap();
        let numbered = numbered_declaration();
        let numbered_type = numbered.record_type.as_ref().unwrap();
        let breadth = record(
            "sase_blog_zettel/breadth_and_depth.md",
            "Breadth and Depth",
            vec![("status", scalar("seed")), ("section", scalar("what"))],
            Some("2026-11-14"),
        );
        let records = [breadth.clone()];
        let plain_tracks = outlined_tracks(&plain, &records);
        let numbered_tracks = outlined_tracks(&numbered, &records);
        let plain_rendered = render_track(
            &plain,
            plain_type,
            by_value(&plain_tracks, "what"),
            &HashMap::new(),
            &plain_tracks,
            &records,
        );
        let numbered_rendered = render_track(
            &numbered,
            numbered_type,
            by_value(&numbered_tracks, "what"),
            &HashMap::new(),
            &numbered_tracks,
            &records,
        );
        assert_ne!(plain_rendered, numbered_rendered);
        assert_eq!(
            classify_track(Some(&plain_rendered), &numbered_rendered),
            TrackState::Stale
        );
        assert_eq!(
            classify_track(Some(&numbered_rendered), &numbered_rendered),
            TrackState::Current
        );
        // The old parent-lede writer left own records bare and numbered its
        // child sections from one. Its valid trailer still classifies stale.
        let (numbered_body, _) = numbered_rendered
            .rsplit_once("<!-- bob:track v1 sha256:")
            .expect("writer trailer");
        let old_rule_body = numbered_body
            .replace("\n## 1. Breadth and Depth\n", "\n## Breadth and Depth\n")
            .replace(
                "\n## 2. 📜 Prompt language (macros)\n",
                "\n## 1. 📜 Prompt language (macros)\n",
            )
            .replace(
                "\n## 3. 🛠️ Tools + Compute\n",
                "\n## 2. 🛠️ Tools + Compute\n",
            );
        let old_rule_rendered = format!(
            "{old_rule_body}<!-- bob:track v1 sha256:{} -->\n",
            link_blind_digest(&old_rule_body)
        );
        assert_eq!(
            classify_track(Some(&old_rule_rendered), &numbered_rendered),
            TrackState::Stale
        );
        let second_render = render_track(
            &numbered,
            numbered_type,
            by_value(&numbered_tracks, "what"),
            &HashMap::new(),
            &numbered_tracks,
            &records,
        );
        assert_eq!(second_render, numbered_rendered);
        let edited = numbered_rendered.replacen("title:", "title: edited", 1);
        assert_eq!(
            classify_track(Some(&edited), &numbered_rendered),
            TrackState::Edited
        );
        assert!(classify_orphan(&numbered_rendered));
    }

    #[test]
    fn hidden_notes_hide_subtrees_and_count_on_page_and_cards() {
        let declaration = album(EAT_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let mixed = record(
            "eat/mixed.md",
            "Mixed",
            vec![("status", scalar("liked")), ("category", scalar("coffee"))],
            Some("2026-11-23"),
        );
        let all_hidden = record(
            "eat/all_hidden.md",
            "All Hidden",
            vec![("status", scalar("liked")), ("category", scalar("coffee"))],
            Some("2026-11-24"),
        );
        // A nested #hide under an already-hidden parent counts once.
        let mixed_raw = concat!(
            "---\n",
            "title: Mixed\n",
            "---\n",
            "# Mixed\n",
            "\n",
            "## Notes\n",
            "\n",
            "- Visible keep\n",
            "- Rec parent #hide\n",
            "  - Why: hidden why #hide\n",
            "  - Where: hidden where\n",
            "- Another visible\n",
        );
        let all_hidden_raw = concat!(
            "---\n",
            "title: All Hidden\n",
            "---\n",
            "# All Hidden\n",
            "\n",
            "## Notes\n",
            "\n",
            "- First secret #hide\n",
            "- Second secret #hide\n",
            "  - nested child\n",
        );
        let (mixed_body, mixed_hidden) =
            super::projected_member_body(mixed_raw, "eat");
        assert_eq!(mixed_hidden, 1);
        assert!(mixed_body.contains("Visible keep"));
        assert!(mixed_body.contains("Another visible"));
        assert!(!mixed_body.contains("Rec parent"));
        assert!(!mixed_body.contains("hidden why"));
        assert!(!mixed_body.contains("hidden where"));
        let (hidden_body, hidden_count) =
            super::projected_member_body(all_hidden_raw, "eat");
        assert_eq!(hidden_count, 2);
        assert!(!hidden_body.contains("First secret"));
        assert!(!hidden_body.contains("Second secret"));
        assert!(!hidden_body.contains("nested child"));
        // Hiding emptied the Notes section, so no Notes heading survives
        // the body cache (demotion would otherwise render ### Notes).
        assert!(
            !hidden_body.lines().any(|line| line.trim() == "## Notes"),
            "all-hidden body keeps a Notes heading:\n{hidden_body}"
        );

        let liked = membership(
            "status",
            "liked",
            "💚 Liked",
            &[mixed.clone(), all_hidden.clone()],
        );
        let tracks =
            [liked.clone(), membership("status", "try", "🔖 To try", &[])];
        let texts = HashMap::from([
            (mixed.path.clone(), mixed_raw.to_owned()),
            (all_hidden.path.clone(), all_hidden_raw.to_owned()),
        ]);
        let rendered = render_track(
            &declaration,
            record_type,
            &liked,
            &texts,
            &tracks,
            &[mixed, all_hidden],
        );
        assert_render_contract(&rendered);
        // Page tally carries the inclusive total before any lede.
        assert!(
            rendered.contains("> [!track] 2 restaurants · 3 hidden notes\n"),
            "{rendered}"
        );
        // Per-record meta appends the count as plain trailing text.
        assert!(rendered.contains("· 1 hidden note\n"), "{rendered}");
        assert!(rendered.contains("· 2 hidden notes\n"), "{rendered}");
        assert!(!rendered.contains("Rec parent"));
        assert!(!rendered.contains("First secret"));
        assert!(rendered.contains("Visible keep"));
        // The all-hidden record keeps no Notes heading after demotion.
        let hidden_idx =
            rendered.find("## All Hidden").expect("all-hidden record");
        let hidden_block = &rendered[hidden_idx..];
        let hidden_end = hidden_block
            .find("<!-- bob:track")
            .map(|index| &hidden_block[..index])
            .unwrap_or(hidden_block);
        assert!(
            !hidden_end.lines().any(|line| line.trim() == "### Notes"),
            "all-hidden record keeps a Notes heading:\n{hidden_end}"
        );
    }

    #[test]
    fn hidden_notes_parent_tally_sums_subtrack_records() {
        let declaration = album(NESTED_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let what_record =
            record("eat/a.md", "A", vec![("section", scalar("what"))], None);
        let macros_record =
            record("eat/b.md", "B", vec![("section", scalar("macros"))], None);
        let tools_record =
            record("eat/c.md", "C", vec![("section", scalar("tools"))], None);
        let what = nested_membership(
            &declaration,
            "what",
            std::slice::from_ref(&what_record),
            &[
                what_record.clone(),
                macros_record.clone(),
                tools_record.clone(),
            ],
        );
        let macros = nested_membership(
            &declaration,
            "macros",
            std::slice::from_ref(&macros_record),
            std::slice::from_ref(&macros_record),
        );
        let tools = nested_membership(
            &declaration,
            "tools",
            std::slice::from_ref(&tools_record),
            std::slice::from_ref(&tools_record),
        );
        let intro = nested_membership(&declaration, "intro", &[], &[]);
        let tracks = [intro, what.clone(), macros, tools.clone()];
        let texts = HashMap::from([
            (
                what_record.path.clone(),
                concat!(
                    "---\ntitle: A\n---\n# A\n\n## Notes\n\n",
                    "- Keep A\n- Drop A #hide\n",
                )
                .to_owned(),
            ),
            (
                macros_record.path.clone(),
                concat!(
                    "---\ntitle: B\n---\n# B\n\n## Notes\n\n",
                    "- Drop B one #hide\n- Drop B two #hide\n",
                )
                .to_owned(),
            ),
            (
                tools_record.path.clone(),
                "---\ntitle: C\n---\n# C\n\n## Notes\n\nKeep C.\n".to_owned(),
            ),
        ]);
        let rendered = render_track(
            &declaration,
            record_type,
            &what,
            &texts,
            &tracks,
            &[what_record, macros_record, tools_record],
        );
        assert_render_contract(&rendered);
        // Inclusive page total: 1 (own) + 2 (macros subtrack).
        assert!(rendered.contains(" · 3 hidden notes\n"), "{rendered}");
        assert!(rendered.contains("· 1 hidden note\n"), "{rendered}");
        assert!(rendered.contains("· 2 hidden notes\n"), "{rendered}");
        // Child section captions keep today's bytes: no hidden segment.
        for line in rendered.lines() {
            if line.contains("↓ Section") {
                assert!(
                    !line.contains("hidden"),
                    "section caption gained a hidden segment: {line}"
                );
            }
        }
    }

    #[test]
    fn hidden_notes_footnote_definition_left_by_a_hidden_ref_stays() {
        // v1 accepts this orphan: only list-item subtrees hide, so a
        // footnote definition referenced solely from a hidden note stays
        // in the stored track body.
        let raw = concat!(
            "---\ntitle: Foot\n---\n# Foot\n\n## Notes\n\n",
            "- Visible keep\n",
            "- Secret #hide with ref [^orphan]\n",
            "\n",
            "[^orphan]: orphan definition.\n",
        );
        let (body, hidden) = super::projected_member_body(raw, "eat");
        assert_eq!(hidden, 1);
        assert!(!body.contains("Secret"));
        assert!(body.contains("orphan definition"));
    }

    #[test]
    fn track_without_hide_has_no_hidden_segments_and_rerenders_clean() {
        let declaration = album(EAT_ALBUM, "eat.md");
        let record_type = declaration.record_type.as_ref().unwrap();
        let coffee = record(
            "eat/blue_bottle.md",
            "Blue Bottle Coffee",
            vec![("status", scalar("liked")), ("category", scalar("coffee"))],
            Some("2026-11-23"),
        );
        let raw = concat!(
            "---\ntitle: Blue Bottle Coffee\n---\n",
            "# Blue Bottle Coffee\n\n## Notes\n\n",
            "Friendly service and a quiet table.\n",
        );
        let passthrough =
            crate::native::markdown::hidden_notes::hide_record_notes(raw);
        assert_eq!(passthrough.hidden, 0);
        assert_eq!(passthrough.text, raw);
        let liked = membership(
            "status",
            "liked",
            "💚 Liked",
            std::slice::from_ref(&coffee),
        );
        let tracks =
            [liked.clone(), membership("status", "try", "🔖 To try", &[])];
        let texts = HashMap::from([(coffee.path.clone(), raw.to_owned())]);
        let all = [coffee.clone()];
        let first = render_track(
            &declaration,
            record_type,
            &liked,
            &texts,
            &tracks,
            &all,
        );
        assert!(!first.contains("hidden note"), "{first}");
        assert!(!first.contains("hidden notes"), "{first}");
        let second = render_track(
            &declaration,
            record_type,
            &liked,
            &texts,
            &tracks,
            &all,
        );
        assert_eq!(first, second);
        assert_eq!(classify_track(Some(&first), &second), TrackState::Current);
    }

    #[test]
    fn numbered_bodies_stay_unnumbered_in_shared_cache() {
        let declaration = numbered_declaration();
        let record_type = declaration.record_type.as_ref().unwrap();
        let shared = record(
            "sase_blog_zettel/agent_control_flow.md",
            "Agent Control Flow",
            vec![("status", scalar("seed")), ("section", scalar("macros"))],
            Some("2026-11-15"),
        );
        let records = [shared.clone()];
        let tracks = outlined_tracks(&declaration, &records);
        let texts = HashMap::from([(
            shared.path.clone(),
            "---\ntitle: Agent Control Flow\n---\n# Agent Control Flow\n\n## Notes\n\nBody.\n"
                .to_owned(),
        )]);
        let mut cache = TrackBodyCache::new();
        let parent = render_track_with_cache(
            &declaration,
            record_type,
            by_value(&tracks, "what"),
            &texts,
            &tracks,
            &records,
            None,
            &mut cache,
        );
        let leaf = render_track_with_cache(
            &declaration,
            record_type,
            by_value(&tracks, "macros"),
            &texts,
            &tracks,
            &records,
            None,
            &mut cache,
        );
        assert!(parent.contains("### 1.1 Agent Control Flow"), "{parent}");
        assert!(leaf.contains("## 1. Agent Control Flow"), "{leaf}");
        assert_ne!(parent, leaf);
    }
}
