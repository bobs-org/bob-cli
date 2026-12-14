//! Engine-neutral record projection shared by album editions and tracks.
//!
//! The album edition (`highlights_ref::note_snapshot::album`) owned these
//! helpers first; they move here so `bob albums sync` track rendering can
//! reuse the exact field classification, featured rule, and chrome pass
//! without rendering. No I/O, no vault access: pure functions over note
//! bytes and already-indexed records.

use chrono::NaiveDate;

use crate::native::{
    albums::grouping::GroupingRecord,
    albums::prose_binding::{ORDER_FIELD, PLACEMENT_FIELD},
    albums::prose_contract::contract_field,
    albums::{output::split_icon, walk::is_walk_or_nav_line},
    markdown::{closes_fence, fence_marker, MarkdownFence},
    records::{
        catalog::IndexedRecord,
        choice_outline::ChoiceOutline,
        plan::yaml_to_inputs,
        schema::{
            validate_literal_values, FieldKind, RecordField, RecordScalar,
            RecordValue,
        },
        IndexedFieldValue,
    },
};

/// Card density: full card, compact row, or bare row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlbumDensity {
    Full,
    Row,
    Bare,
}

/// One classified schema-field value for a record card.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FieldDisplay {
    Choice {
        value: String,
        label: String,
        /// Ancestor labels for a nested choice, root first.
        ancestors: Vec<String>,
    },
    Featured {
        text: String,
    },
    FeaturedStub,
    /// The bound draft's `placement`: how the post uses this record.
    Cue {
        text: String,
    },
    MetaText {
        label: String,
        text: String,
    },
    MetaNumber {
        label: String,
        number: f64,
        raw: String,
    },
    MetaLink {
        label: String,
        phrase: String,
        target_route: String,
        same_album: bool,
        raw: String,
    },
    MetaUrl {
        label: String,
        host: String,
        url: String,
    },
    MetaDate {
        label: String,
        date: NaiveDate,
    },
    MissingRequired {
        label: String,
    },
    Invalid {
        label: String,
        raw: String,
    },
}

/// One schema field on one record card, in schema order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlbumField {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) display: FieldDisplay,
}

/// Album-wide featured text fields: Text, non-list, no suggest, longest
/// value across members at least 80 chars. On a `prose` album the fields
/// that say where a beat goes are never the record's own text.
pub(crate) fn featured_field_keys(
    fields: &[crate::native::records::schema::RecordField],
    indexed: &[IndexedRecord],
    prose: bool,
) -> Vec<String> {
    let longest: std::collections::HashMap<String, usize> = indexed
        .iter()
        .flat_map(|record| {
            record.fields.iter().filter_map(|entry| {
                yaml_to_inputs(&entry.raw_value)
                    .map(|inputs| (entry.key.clone(), inputs))
            })
        })
        .fold(
            std::collections::HashMap::new(),
            |mut values, (key, inputs)| {
                let count = inputs
                    .iter()
                    .map(|input| input.chars().count())
                    .max()
                    .unwrap_or_default();
                values
                    .entry(key)
                    .and_modify(|old| *old = (*old).max(count))
                    .or_insert(count);
                values
            },
        );
    featured_keys(fields, longest, prose)
}

/// The same album-wide featured rule for records already projected through
/// the album grouping model.
pub(crate) fn featured_grouping_field_keys(
    fields: &[crate::native::records::schema::RecordField],
    records: &[GroupingRecord],
    prose: bool,
) -> Vec<String> {
    let longest: std::collections::HashMap<String, usize> = records
        .iter()
        .flat_map(|record| record.fields.iter())
        .filter_map(|(key, value)| {
            let inputs = match value {
                IndexedFieldValue::Scalar(text) => vec![text],
                IndexedFieldValue::List(items) => items.iter().collect(),
                IndexedFieldValue::Null | IndexedFieldValue::Unsupported => {
                    return None;
                }
            };
            Some((key.clone(), inputs))
        })
        .fold(
            std::collections::HashMap::new(),
            |mut values, (key, inputs)| {
                let count = inputs
                    .iter()
                    .map(|input| input.chars().count())
                    .max()
                    .unwrap_or_default();
                values
                    .entry(key)
                    .and_modify(|old| *old = (*old).max(count))
                    .or_insert(count);
                values
            },
        );
    featured_keys(fields, longest, prose)
}

fn featured_keys(
    fields: &[crate::native::records::schema::RecordField],
    longest: std::collections::HashMap<String, usize>,
    prose: bool,
) -> Vec<String> {
    fields
        .iter()
        .filter(|field| {
            matches!(field.kind, FieldKind::Text)
                && !field.list
                && !field.suggest
                && !(prose && contract_field(&field.key).is_some())
                && longest.get(&field.key).copied().unwrap_or_default() >= 80
        })
        .map(|field| field.key.clone())
        .collect()
}

/// Stub claim text: empty or punctuation only (`...` or `…`).
pub(crate) fn is_stub_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed
        .chars()
        .all(|ch| ch == '.' || ch == '…' || ch == ' ' || ch == '\t')
}

/// Classify one record's schema fields for display, in schema order.
/// Skips the grouping field; `created` renders as `Added <date>` even when
/// it is not a schema field. A `prose` album shows `placement` as its cue
/// and leaves out `order`, which the page order already says.
#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_member_fields(
    record: &IndexedRecord,
    fields: &[crate::native::records::schema::RecordField],
    featured_keys: &[String],
    group_field: Option<&str>,
    snapshot_date: NaiveDate,
    album_stem: &str,
    prose: bool,
) -> Vec<AlbumField> {
    let values: std::collections::HashMap<String, Option<Vec<String>>> = record
        .fields
        .iter()
        .map(|entry| (entry.key.clone(), yaml_to_inputs(&entry.raw_value)))
        .collect();
    let created = values
        .get("created")
        .and_then(Option::as_ref)
        .and_then(|inputs| created_date(inputs));
    classify_member_values(
        &record
            .fields
            .iter()
            .map(|entry| entry.key.clone())
            .collect::<Vec<_>>(),
        &values,
        created,
        fields,
        featured_keys,
        group_field,
        snapshot_date,
        album_stem,
        prose,
    )
}

/// Classify one already-projected album member. Track rendering consumes the
/// same value model as album editions, while avoiding a second YAML parse of
/// the full record note.
pub(crate) fn classify_grouping_member_fields(
    record: &GroupingRecord,
    fields: &[crate::native::records::schema::RecordField],
    featured_keys: &[String],
    group_field: Option<&str>,
    snapshot_date: NaiveDate,
    album_stem: &str,
    prose: bool,
) -> Vec<AlbumField> {
    let mut values = std::collections::HashMap::new();
    let mut keys = Vec::with_capacity(record.fields.len());
    for (key, value) in &record.fields {
        keys.push(key.clone());
        let inputs = match value {
            IndexedFieldValue::Scalar(text) => Some(vec![text.clone()]),
            IndexedFieldValue::List(items) => Some(items.clone()),
            IndexedFieldValue::Null | IndexedFieldValue::Unsupported => None,
        };
        values.insert(key.clone(), inputs);
    }
    classify_member_values(
        &keys,
        &values,
        record.created,
        fields,
        featured_keys,
        group_field,
        snapshot_date,
        album_stem,
        prose,
    )
}

#[allow(clippy::too_many_arguments)]
fn classify_member_values(
    keys: &[String],
    values: &std::collections::HashMap<String, Option<Vec<String>>>,
    created: Option<NaiveDate>,
    fields: &[crate::native::records::schema::RecordField],
    featured_keys: &[String],
    group_field: Option<&str>,
    snapshot_date: NaiveDate,
    album_stem: &str,
    prose: bool,
) -> Vec<AlbumField> {
    let mut out = Vec::new();
    for field in fields {
        if Some(field.key.as_str()) == group_field
            || (prose && field.key == ORDER_FIELD)
        {
            continue;
        }
        if !keys.iter().any(|key| key == &field.key) {
            if field.required {
                out.push(AlbumField {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    display: FieldDisplay::MissingRequired {
                        label: field.label.clone(),
                    },
                });
            }
            continue;
        }
        let Some(inputs) = values.get(&field.key).and_then(Option::as_ref)
        else {
            if field.required {
                out.push(AlbumField {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    display: FieldDisplay::MissingRequired {
                        label: field.label.clone(),
                    },
                });
            }
            continue;
        };
        if inputs.iter().all(|input| input.trim().is_empty()) {
            if featured_keys.contains(&field.key) {
                out.push(AlbumField {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    display: FieldDisplay::FeaturedStub,
                });
                continue;
            }
            if field.required {
                out.push(AlbumField {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    display: FieldDisplay::MissingRequired {
                        label: field.label.clone(),
                    },
                });
            }
            continue;
        }
        match validate_literal_values(field, inputs, snapshot_date) {
            Ok(value) => {
                if prose
                    && field.key == PLACEMENT_FIELD
                    && let RecordValue::Scalar(RecordScalar::Text(text)) =
                        &value
                {
                    out.push(AlbumField {
                        key: field.key.clone(),
                        label: field.label.clone(),
                        display: FieldDisplay::Cue { text: text.clone() },
                    });
                    continue;
                }
                if featured_keys.contains(&field.key) {
                    match &value {
                        RecordValue::Scalar(RecordScalar::Text(text)) => {
                            if is_stub_text(text) {
                                out.push(AlbumField {
                                    key: field.key.clone(),
                                    label: field.label.clone(),
                                    display: FieldDisplay::FeaturedStub,
                                });
                            } else {
                                out.push(AlbumField {
                                    key: field.key.clone(),
                                    label: field.label.clone(),
                                    display: FieldDisplay::Featured {
                                        text: text.clone(),
                                    },
                                });
                            }
                            continue;
                        }
                        _ => {
                            out.push(AlbumField {
                                key: field.key.clone(),
                                label: field.label.clone(),
                                display: FieldDisplay::FeaturedStub,
                            });
                            continue;
                        }
                    }
                }
                match value {
                    RecordValue::Scalar(RecordScalar::Choice(choice)) => {
                        let (label, ancestors) =
                            choice_label_and_ancestors(field, &choice);
                        let _ = split_icon(&label);
                        out.push(AlbumField {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            display: FieldDisplay::Choice {
                                value: choice,
                                label,
                                ancestors,
                            },
                        });
                    }
                    RecordValue::List(values) => {
                        // Lists only occur for choice fields here (featured
                        // fields are non-list). Emit one chip per member.
                        for scalar in values {
                            if let RecordScalar::Choice(choice) = scalar {
                                let (label, ancestors) =
                                    choice_label_and_ancestors(field, &choice);
                                out.push(AlbumField {
                                    key: field.key.clone(),
                                    label: field.label.clone(),
                                    display: FieldDisplay::Choice {
                                        value: choice,
                                        label,
                                        ancestors,
                                    },
                                });
                            }
                        }
                    }
                    RecordValue::Scalar(RecordScalar::Text(text)) => {
                        out.push(AlbumField {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            display: FieldDisplay::MetaText {
                                label: field.label.clone(),
                                text,
                            },
                        });
                    }
                    RecordValue::Scalar(RecordScalar::Number(number)) => {
                        out.push(AlbumField {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            display: FieldDisplay::MetaNumber {
                                label: field.label.clone(),
                                number,
                                raw: inputs.join(", "),
                            },
                        });
                    }
                    RecordValue::Scalar(RecordScalar::Link(raw)) => {
                        let (phrase, target, same) =
                            link_parts(&raw, album_stem);
                        out.push(AlbumField {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            display: FieldDisplay::MetaLink {
                                label: field.label.clone(),
                                phrase,
                                target_route: target,
                                same_album: same,
                                raw,
                            },
                        });
                    }
                    RecordValue::Scalar(RecordScalar::Url(url)) => {
                        let host =
                            url.host_str().unwrap_or_default().to_owned();
                        out.push(AlbumField {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            display: FieldDisplay::MetaUrl {
                                label: field.label.clone(),
                                host,
                                url: url.to_string(),
                            },
                        });
                    }
                    RecordValue::Scalar(RecordScalar::Date(date)) => {
                        let resolved = date.resolve(snapshot_date);
                        if let Some(resolved) = resolved {
                            out.push(AlbumField {
                                key: field.key.clone(),
                                label: field.label.clone(),
                                display: FieldDisplay::MetaDate {
                                    label: field.label.clone(),
                                    date: resolved,
                                },
                            });
                        }
                    }
                }
            }
            Err(_) => {
                out.push(AlbumField {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    display: FieldDisplay::Invalid {
                        label: field.label.clone(),
                        raw: inputs.join(", "),
                    },
                });
            }
        }
    }
    // `created` renders as `Added <date>` even when it is not a schema field.
    if let Some(date) = created
        && !out.iter().any(|field| field.key == "created")
    {
        out.push(AlbumField {
            key: "created".to_owned(),
            label: "Added".to_owned(),
            display: FieldDisplay::MetaDate {
                label: "Added".to_owned(),
                date,
            },
        });
    }
    out
}

fn created_date(inputs: &[String]) -> Option<NaiveDate> {
    let first = inputs.first()?;
    NaiveDate::parse_from_str(first.trim().get(..10).unwrap_or(""), "%Y-%m-%d")
        .ok()
}

/// Split a raw link value into display phrase, target route, and whether the
/// target sits inside this album's folder.
pub(crate) fn link_parts(
    raw: &str,
    album_stem: &str,
) -> (String, String, bool) {
    let inner = raw
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
        .unwrap_or(raw);
    let (target, alias) = inner.split_once('|').unwrap_or((inner, ""));
    let phrase = if alias.is_empty() {
        crate::native::capture_block_ids::wikilink_phrase(inner)
    } else {
        alias.to_owned()
    };
    let base = target.split('#').next().unwrap_or(target).trim();
    let target_route = base
        .strip_suffix(".md")
        .or_else(|| base.strip_suffix(".MD"))
        .unwrap_or(base)
        .to_owned();
    let same = target_route == album_stem
        || target_route.starts_with(&format!("{album_stem}/"));
    (phrase, target_route, same)
}

fn choice_label_and_ancestors(
    field: &RecordField,
    choice: &str,
) -> (String, Vec<String>) {
    let FieldKind::Choices(choices) = &field.kind else {
        return (choice.to_owned(), Vec::new());
    };
    let label = choices
        .iter()
        .find(|item| item.value == choice)
        .map_or_else(|| choice.to_owned(), |item| item.label.clone());
    let ancestors = ChoiceOutline::build(&field.key, choices, field.list)
        .ok()
        .map(|outline| {
            outline
                .ancestors(choice)
                .into_iter()
                .map(|node| node.label.clone())
                .collect()
        })
        .unwrap_or_default();
    (label, ancestors)
}

/// Chrome-stripped record body plus removal counters.
pub(crate) struct ChromeResult {
    pub(crate) body_text: String,
    pub(crate) walk_lines_removed: usize,
    pub(crate) legacy_omitted: usize,
}

/// Count the frontmatter fence at the top of split lines.
pub(crate) fn frontmatter_line_count(lines: &[&str]) -> usize {
    if lines.first().is_some_and(|first| first.trim() == "---") {
        for (index, line) in lines.iter().enumerate().skip(1) {
            if line.trim() == "---" {
                return index + 1;
            }
        }
    }
    0
}

/// Strip record chrome: the walk/nav line, then (unless kept) a legacy
/// `## Source` dump. Fence tracking uses the shared Markdown fence parser,
/// so an info string never closes a fence and four-space indented fences
/// never open one. Leading and trailing blank lines are trimmed; a blank
/// remainder means no body.
pub(crate) fn record_chrome(
    raw: &str,
    album_stem: &str,
    include_legacy_sources: bool,
) -> ChromeResult {
    let lines: Vec<&str> = raw.lines().collect();
    let skip_front = frontmatter_line_count(&lines);
    let mut open: Option<MarkdownFence> = None;
    let mut kept: Vec<String> = Vec::new();
    let mut walk_lines_removed = 0usize;
    let mut legacy_omitted = 0usize;
    let mut index = skip_front;
    while index < lines.len() {
        let line = lines[index];
        if let Some(marker) = open {
            kept.push(line.to_owned());
            if closes_fence(line, marker) {
                open = None;
            }
            index += 1;
            continue;
        }
        if let Some(marker) = fence_marker(line) {
            kept.push(line.to_owned());
            open = Some(marker);
            index += 1;
            continue;
        }
        if is_walk_or_nav_line(line, album_stem) {
            walk_lines_removed += 1;
            index += 1;
            continue;
        }
        if !include_legacy_sources
            && let Some(end) = legacy_source_section_end(&lines, index)
        {
            legacy_omitted += 1;
            index = end;
            continue;
        }
        kept.push(line.to_owned());
        index += 1;
    }
    // Trim leading and trailing blank lines; blank remainder means no body.
    while kept.first().is_some_and(|line| line.trim().is_empty()) {
        kept.remove(0);
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    ChromeResult {
        body_text: kept.join("\n"),
        walk_lines_removed,
        legacy_omitted,
    }
}

/// End line (exclusive) of a legacy `## Source` dump starting at `start`,
/// or `None` when the section is not a bare single-fenced dump.
pub(crate) fn legacy_source_section_end(
    lines: &[&str],
    start: usize,
) -> Option<usize> {
    let heading = lines.get(start)?;
    if !is_source_heading(heading) {
        return None;
    }
    let mut cursor = start + 1;
    // Skip blank lines after the heading.
    while cursor < lines.len() && lines[cursor].trim().is_empty() {
        cursor += 1;
    }
    // Expect exactly one fenced block.
    let fence_line = lines.get(cursor)?;
    let info = fence_info(fence_line)?;
    if !(info.is_empty() || info == "text" || info == "plain") {
        return None;
    }
    cursor += 1;
    // Walk to the closing fence.
    let mut closed = false;
    while cursor < lines.len() {
        let line = lines[cursor];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            closed = true;
            cursor += 1;
            break;
        }
        cursor += 1;
    }
    if !closed {
        return None;
    }
    // After the fence, only blank lines until the next H1/H2 or EOF.
    let mut end = cursor;
    while end < lines.len() {
        let line = lines[end];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            return None;
        }
        if trimmed.starts_with("## ") || trimmed.starts_with("# ") {
            break;
        }
        if !line.trim().is_empty() {
            // Any prose keeps the section.
            return None;
        }
        end += 1;
    }
    Some(end)
}

/// Exactly-H2 `## Source` (not H3+) marks a legacy dump section.
pub(crate) fn is_source_heading(line: &str) -> bool {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("##") {
        // Require exactly H2 (not H3+) and title Source.
        if rest.starts_with('#') {
            return false;
        }
        return rest.trim() == "Source";
    }
    false
}

fn fence_info(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("```") {
        return Some(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("~~~") {
        return Some(rest.trim().to_owned());
    }
    None
}
