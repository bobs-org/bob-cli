//! Deterministic Markdown rendering for stored album track projections.

use std::collections::HashMap;

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

use super::{track_ancestors, track_link, TrackMembership};
use crate::native::{
    albums::{
        grouping::{
            group_field, group_records_with_outlines, GroupingRecord,
            RecordGrouping,
        },
        index::{tally_text, RecordNouns},
        projection::{
            classify_grouping_member_fields, featured_grouping_field_keys,
            record_chrome, FieldDisplay,
        },
        report::{resolved_plural, resolved_singular},
        walk::sanitize_walk_label,
        AlbumDeclaration,
    },
    markdown::{
        atx_heading, closes_fence, fence_marker, setext_underline,
        MarkdownFence,
    },
    notebooks::catalog::inert_text,
    records::{schema::RecordType, yaml_string_scalar},
};

// Stay at 1 so existing signed pages classify Stale and the next sync adds `parent`.
const TRACK_VERSION: u32 = 1;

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
pub(crate) fn render_track(
    declaration: &AlbumDeclaration,
    record_type: &RecordType,
    membership: &TrackMembership,
    member_texts: &HashMap<String, String>,
    all_tracks_of_field: &[TrackMembership],
    all_records: &[GroupingRecord],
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
    let ancestors = outline
        .as_ref()
        .and_then(|outline| outline.node(&membership.value))
        .map(|node| node.ancestors.clone())
        .unwrap_or_default();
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
    out.push_str("aliases:\n");
    let alias = match &outline {
        Some(outline) if parent_key.is_some() => {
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
        }
        _ => format!(
            "{} · {} · {}",
            declaration.title, field.label, membership.label
        ),
    };
    out.push_str(&format!("  - {}\n", yaml_string_scalar(&alias)));
    out.push_str("---\n\n");

    out.push_str(&render_track_walk_line(
        declaration,
        membership,
        all_tracks_of_field,
    ));
    out.push_str("\n\n");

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
    let member_noun = inert_text(&singular.to_lowercase());
    let album_label =
        sanitize_walk_label(&declaration.title, &declaration.stem);
    out.push_str(&format!("> [!track] {tally}\n"));
    let relation = if field.list { "includes" } else { "is" };
    out.push_str(&format!(
        "> Every {member_noun} in [[{}|{}]] whose {} {relation} {}{}\n",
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

    let featured_keys =
        featured_grouping_field_keys(&record_type.fields, all_records);
    // Parent pages still list their direct records only in this phase;
    // chapters that inline the subtree arrive in `chapter_pages`.
    for member in &membership.direct_members {
        let typed = classify_grouping_member_fields(
            member,
            &record_type.fields,
            &featured_keys,
            None,
            member.created.unwrap_or_else(|| {
                NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid epoch")
            }),
            &declaration.stem,
        );
        let raw = member_texts
            .get(&member.path)
            .map(String::as_str)
            .unwrap_or("");
        let body = render_member_body(raw, member, &declaration.stem);
        let meta = render_member_meta(
            declaration,
            member,
            &typed,
            field,
            &membership.value,
        );
        out.push_str(&format!(
            "\n## {}\n\n{}\n",
            sanitize_walk_label(&member.title, &member.stem),
            meta
        ));
        if let Some(featured) = typed
            .iter()
            .find(|value| featured_keys.contains(&value.key))
        {
            match &featured.display {
                FieldDisplay::Featured { text } => {
                    out.push('\n');
                    out.push_str(&render_featured(
                        &featured.label,
                        text,
                        &declaration.stem,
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
    let group_outline = group_field(fields)
        .and_then(|field| declaration.effective_outline(&field.key));
    let index_outline = declaration
        .index_group_by
        .as_deref()
        .and_then(|key| declaration.effective_outline(key));
    group_records_with_outlines(
        fields,
        declaration.index_by.as_deref(),
        declaration.index_group_by.as_deref(),
        &declaration.index_facets,
        members,
        group_outline,
        index_outline,
    )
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

fn render_member_meta(
    declaration: &AlbumDeclaration,
    member: &GroupingRecord,
    typed_fields: &[crate::native::albums::projection::AlbumField],
    track_field: &crate::native::records::schema::RecordField,
    track_value: &str,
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
            FieldDisplay::Featured { .. } | FieldDisplay::FeaturedStub => {}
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

fn render_member_body(
    raw: &str,
    member: &GroupingRecord,
    album_stem: &str,
) -> String {
    let tidy =
        crate::native::records::notes_section::strip_empty_notes_sections(raw)
            .unwrap_or_else(|| raw.to_owned());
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
    demote_and_neutralize(&chrome.body_text, album_stem, &member.stem)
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
                &demoted_heading(level, title),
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
                &demoted_heading(level, line.trim()),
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

fn demoted_heading(level: usize, title: &str) -> String {
    if level >= 6 {
        return format!("**{}**", title.trim());
    }
    let output_level = match level {
        1 | 2 => 3,
        3..=5 => level + 1,
        _ => 6,
    };
    format!("{} {}", "#".repeat(output_level), title.trim())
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
        let transformed = demote_and_neutralize(body, "eat", "z1");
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

        // Parent page: album hub, direct-only body, inclusive tally.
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
        assert!(parent_rendered.contains("> [!track] 3 spots"));
        // Direct body only: B and C belong to subtracks, not to the parent.
        assert!(parent_rendered.contains("## A"));
        assert!(!parent_rendered.contains("## B"));
        assert!(!parent_rendered.contains("## C"));
        // Sibling ring for the parent level (intro ↔ what).
        assert!(parent_rendered.contains("eat/tracks/section/intro"));
    }
}
