//! Pure records-index renderer and host_catalog region planner.
//!
//! Rendering is a function of one album declaration plus already-grouped
//! folder members. Region planning patches the owned `[!records]` callout
//! without scanning the vault again.

use std::path::PathBuf;

use super::{
    grouping::{display_value, GroupingRecord, RecordGroup, RecordGrouping},
    output::{lowercase_rest, split_icon},
    AlbumFinding, AlbumIssueSeverity,
};
use crate::native::{
    host_catalog::{
        self, canonical_callout, FileEdit, HostOutcome, Placement, RegionSpec,
    },
    notebooks::catalog::inert_text,
    records::{
        schema::{FieldKind, RecordField},
        IndexedFieldValue,
    },
};

pub(crate) const ALIAS_DROP: &[char] = &['|', '[', ']', '#', '^'];

/// Documented JSON/report states for one album's records index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexState {
    Current,
    Missing,
    Stale,
    Damaged,
}

impl IndexState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Missing => "missing",
            Self::Stale => "stale",
            Self::Damaged => "damaged",
        }
    }
}

/// Shared plan consumed by reports, later record writes, and albums sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexPlan {
    pub(crate) state: IndexState,
    pub(crate) callout: Vec<String>,
    pub(crate) edit: Option<FileEdit>,
    pub(crate) findings: Vec<AlbumFinding>,
}

/// `[!records]` region: heading `Records`, first write before the first H2.
pub(crate) fn records_spec(head_title: &str) -> RegionSpec<'_> {
    RegionSpec {
        callout: "records",
        heading: "Records",
        head_title: Some(head_title),
        placement: Placement::BeforeFirstH2,
        legacy: None,
        strict_bare: false,
    }
}

/// Borrowed display nouns for the records index tally.
pub(crate) struct RecordNouns<'a> {
    pub(crate) singular: &'a str,
    pub(crate) plural: &'a str,
}

/// Render the owned callout lines, including the `[!records]` head.
pub(crate) fn render_callout(
    album_stem: &str,
    nouns: &RecordNouns<'_>,
    fields: &[RecordField],
    grouping: &RecordGrouping,
    index_by: Option<&str>,
    total: usize,
) -> Vec<String> {
    let tally = tally_text(nouns, grouping, total);
    let spec = records_spec(&tally);
    let mut rows = vec![">".to_string()];
    if total == 0 {
        rows.push(format!("> Add one with `Name @{album_stem}/`."));
        return canonical_callout(&spec, &rows);
    }
    if grouping.group_field.is_none() {
        for record in &grouping.ungrouped {
            rows.push(record_row(
                0,
                album_stem,
                record,
                &row_facets(record, fields, grouping, index_by, false),
            ));
        }
        return canonical_callout(&spec, &rows);
    }
    // `index_group_by` swaps only the headings; the tally above keeps
    // reading `grouping.groups`.
    let (groups, needs) = match &grouping.index_headings {
        Some(headings) => (&headings.groups, &headings.needs),
        None => (&grouping.groups, &grouping.needs),
    };
    for group in groups {
        rows.extend(render_group(
            album_stem, fields, grouping, index_by, group,
        ));
    }
    if let Some(needs) = needs {
        rows.extend(render_group(
            album_stem, fields, grouping, index_by, needs,
        ));
    }
    canonical_callout(&spec, &rows)
}

/// Plan the records region for one album from already-loaded text.
pub(crate) fn plan_index(
    path: &str,
    contents: Option<&str>,
    album_stem: &str,
    nouns: &RecordNouns<'_>,
    fields: &[RecordField],
    grouping: &RecordGrouping,
    index_by: Option<&str>,
    total: usize,
    folder_complete: bool,
) -> IndexPlan {
    let callout =
        render_callout(album_stem, nouns, fields, grouping, index_by, total);
    if !folder_complete {
        return IndexPlan {
            state: IndexState::Damaged,
            callout,
            edit: None,
            findings: vec![index_error(
                path,
                None,
                format!(
                    "{path}: record folder could not be read completely; the records index was left unchanged"
                ),
            )],
        };
    }
    let Some(text) = contents else {
        return IndexPlan {
            state: IndexState::Damaged,
            callout,
            edit: None,
            findings: vec![index_error(
                path,
                None,
                format!(
                    "{path}: album text was not retained for index planning"
                ),
            )],
        };
    };
    let tally = tally_text(nouns, grouping, total);
    let spec = records_spec(&tally);
    let planned = host_catalog::plan_host_region(
        PathBuf::from(path),
        text,
        &spec,
        &callout,
    );
    match planned.outcome {
        HostOutcome::Nothing => IndexPlan {
            state: IndexState::Damaged,
            callout,
            edit: None,
            findings: vec![index_error(
                path,
                None,
                format!("{path}: records index planning produced no region"),
            )],
        },
        HostOutcome::Current => IndexPlan {
            state: IndexState::Current,
            callout,
            edit: None,
            findings: Vec::new(),
        },
        HostOutcome::Update { state, after: _ } => {
            let index_state = match state {
                host_catalog::EditState::Missing => IndexState::Missing,
                host_catalog::EditState::Stale => IndexState::Stale,
            };
            IndexPlan {
                state: index_state,
                callout,
                edit: planned.edit,
                findings: vec![index_stale(path, index_state)],
            }
        }
        HostOutcome::Damaged(damage) => IndexPlan {
            state: IndexState::Damaged,
            callout,
            edit: None,
            findings: vec![index_error(
                path,
                Some(damage.line),
                format!("{path}: {}", damage.message),
            )],
        },
    }
}

fn render_group(
    album_stem: &str,
    fields: &[RecordField],
    grouping: &RecordGrouping,
    index_by: Option<&str>,
    group: &RecordGroup,
) -> Vec<String> {
    let indent = group.depth;
    let mut lines =
        vec![heading_row(indent, &group.label, group.inclusive_count)];
    let grouped = !group.subgroups.is_empty();
    if grouped {
        for subgroup in &group.subgroups {
            lines.push(heading_row(
                indent + 1,
                &subgroup.display,
                subgroup.members.len(),
            ));
            for record in &subgroup.members {
                lines.push(record_row(
                    indent + 2,
                    album_stem,
                    record,
                    &row_facets(record, fields, grouping, index_by, true),
                ));
            }
        }
    } else {
        for record in &group.members {
            lines.push(record_row(
                indent + 1,
                album_stem,
                record,
                &row_facets(record, fields, grouping, index_by, false),
            ));
        }
    }
    // A choice's own records are always rendered before its child choices.
    // `index_by` headings are part of that own-record block and therefore
    // precede outline children as well.
    for child in &group.children {
        lines.extend(render_group(
            album_stem, fields, grouping, index_by, child,
        ));
    }
    lines
}

fn heading_row(indent: usize, label: &str, count: usize) -> String {
    let pad = "  ".repeat(indent);
    format!("> {pad}- **{}** · {count}", inert_text(label))
}

fn record_row(
    indent: usize,
    album_stem: &str,
    record: &GroupingRecord,
    facets: &[String],
) -> String {
    let pad = "  ".repeat(indent);
    let target = format!("{album_stem}/{}", record.stem);
    let alias = alias_text(&record.title);
    let mut row = format!("> {pad}- [[{target}|{alias}]]");
    if !facets.is_empty() {
        row.push_str(" — ");
        row.push_str(&facets.join(" · "));
    }
    row
}

pub(crate) fn alias_text(title: &str) -> String {
    let stripped: String = title
        .chars()
        .filter(|ch| !ALIAS_DROP.contains(ch))
        .collect();
    inert_text(&stripped)
}

fn row_facets(
    record: &GroupingRecord,
    fields: &[RecordField],
    grouping: &RecordGrouping,
    index_by: Option<&str>,
    grouped: bool,
) -> Vec<String> {
    grouping
        .index_facets
        .iter()
        .filter_map(|key| {
            if grouped
                && !grouping.explicit_facets
                && index_by == Some(key.as_str())
            {
                return None;
            }
            let field = fields.iter().find(|field| field.key == *key)?;
            let text = format_facet(record, field)?;
            // The row already shows the title as its link text.
            if text == record.title.trim() {
                return None;
            }
            let escaped = inert_text(&text);
            if escaped.is_empty() {
                None
            } else {
                Some(escaped)
            }
        })
        .collect()
}

fn format_facet(
    record: &GroupingRecord,
    field: &RecordField,
) -> Option<String> {
    let value = record
        .fields
        .iter()
        .find(|(key, _)| key == &field.key)
        .map(|(_, value)| value)?;
    match value {
        IndexedFieldValue::Null | IndexedFieldValue::Unsupported => None,
        IndexedFieldValue::Scalar(text) if text.trim().is_empty() => None,
        IndexedFieldValue::Scalar(text) => Some(format_scalar(field, text)),
        IndexedFieldValue::List(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter(|item| !item.trim().is_empty())
                .map(|item| format_scalar(field, item))
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
    }
}

fn format_scalar(field: &RecordField, raw: &str) -> String {
    match &field.kind {
        FieldKind::Choices(choices) => choices
            .iter()
            .find(|choice| choice.value == raw.trim())
            .map(|choice| choice.label.clone())
            .unwrap_or_else(|| display_value(raw)),
        FieldKind::Link => display_value(raw),
        FieldKind::Number => raw.trim().to_owned(),
        _ => display_value(raw),
    }
}

pub(crate) fn tally_text(
    nouns: &RecordNouns<'_>,
    grouping: &RecordGrouping,
    total: usize,
) -> String {
    let safe_plural = inert_text(nouns.plural);
    let safe_singular = inert_text(nouns.singular);
    if total == 0 {
        return format!("No {safe_plural} yet");
    }
    if total == 1 {
        let mut parts = vec![format!("1 {safe_singular}")];
        for group in &grouping.groups {
            parts.push(tally_fragment(&group.label, group.count));
        }
        if grouping.needs_status > 0 {
            parts.push(needs_fragment(grouping));
        }
        return parts.join(" · ");
    }
    let mut parts = vec![format!("{total} {safe_plural}")];
    for group in &grouping.groups {
        parts.push(tally_fragment(&group.label, group.count));
    }
    if grouping.needs_status > 0 {
        parts.push(needs_fragment(grouping));
    }
    parts.join(" · ")
}

fn needs_fragment(grouping: &RecordGrouping) -> String {
    let noun = grouping.needs_noun;
    match grouping.needs_status {
        1 => format!("⚠️ 1 needs a {noun}"),
        count => format!("⚠️ {count} need a {noun}"),
    }
}

fn tally_fragment(label: &str, count: usize) -> String {
    let (icon, rest) = split_icon(label);
    let text = inert_text(&lowercase_rest(rest));
    match icon {
        Some(icon) if !text.is_empty() => format!("{icon} {count} {text}"),
        Some(icon) => format!("{icon} {count}"),
        None if !text.is_empty() => format!("{count} {text}"),
        None => count.to_string(),
    }
}

fn index_stale(path: &str, state: IndexState) -> AlbumFinding {
    AlbumFinding {
        code: "album_index_stale",
        severity: AlbumIssueSeverity::Warning,
        path: path.to_owned(),
        line_number: None,
        key_path: None,
        message: format!(
            "the generated records index in {path} is {}; run `bob albums sync`",
            state.as_str()
        ),
        suggestions: vec!["bob albums sync".to_owned()],
    }
}

fn index_error(
    path: &str,
    line: Option<usize>,
    message: String,
) -> AlbumFinding {
    AlbumFinding {
        code: "album_index_damaged",
        severity: AlbumIssueSeverity::Error,
        path: path.to_owned(),
        line_number: line,
        key_path: None,
        message,
        suggestions: Vec::new(),
    }
}

/// `index_by` actually supplies subgroup headings for this group.
#[cfg(test)]
fn group_is_large(count: usize) -> bool {
    count > super::grouping::LARGE_GROUP
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::grouping::{
        group_records, group_records_with_outlines, LARGE_GROUP,
    };
    use crate::native::records::{
        choice_outline::ChoiceOutline,
        schema::{RecordChoice, RecordField},
    };

    fn choices(key: &str, values: &[(&str, &str)]) -> RecordField {
        RecordField {
            key: key.to_owned(),
            label: key.to_owned(),
            kind: FieldKind::Choices(
                values
                    .iter()
                    .map(|(value, label)| RecordChoice {
                        value: (*value).to_owned(),
                        label: (*label).to_owned(),
                        parent: None,
                        description: None,
                        rules: crate::native::records::ChoiceRules::default(),
                    })
                    .collect(),
            ),
            required: false,
            list: false,
            default: None,
            suggest: false,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        }
    }

    fn text(key: &str, suggest: bool) -> RecordField {
        RecordField {
            key: key.to_owned(),
            label: key.to_owned(),
            kind: FieldKind::Text,
            required: false,
            list: false,
            default: None,
            suggest,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        }
    }

    fn number(key: &str) -> RecordField {
        RecordField {
            key: key.to_owned(),
            label: key.to_owned(),
            kind: FieldKind::Number,
            required: false,
            list: false,
            default: None,
            suggest: true,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        }
    }

    fn link(key: &str) -> RecordField {
        RecordField {
            key: key.to_owned(),
            label: key.to_owned(),
            kind: FieldKind::Link,
            required: false,
            list: false,
            default: None,
            suggest: true,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        }
    }

    fn record(
        path: &str,
        title: &str,
        fields: &[(&str, IndexedFieldValue)],
    ) -> GroupingRecord {
        let stem = std::path::Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(path)
            .to_owned();
        GroupingRecord {
            path: path.to_owned(),
            stem,
            title: title.to_owned(),
            created: None,
            fields: fields
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        }
    }

    fn scalar(value: &str) -> IndexedFieldValue {
        IndexedFieldValue::Scalar(value.to_owned())
    }

    fn join(lines: &[String]) -> String {
        lines.join("\n")
    }

    fn nouns<'a>(singular: &'a str, plural: &'a str) -> RecordNouns<'a> {
        RecordNouns { singular, plural }
    }

    fn eat_fields() -> Vec<RecordField> {
        vec![
            choices(
                "status",
                &[
                    ("to_try", "🔖 To try"),
                    ("liked", "💚 Liked"),
                    ("not_liked", "🚫 Not liked"),
                ],
            ),
            text("category", true),
            text("location", true),
        ]
    }

    #[test]
    fn empty_album_renders_the_teaching_index() {
        let fields = eat_fields();
        let grouping = group_records(&fields, Some("location"), None, &[], &[]);
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
        );
        assert_eq!(
            join(&lines),
            "> [!records] No restaurants yet\n>\n> Add one with `Name @eat/`."
        );
    }

    #[test]
    fn eat_shaped_index_is_byte_exact() {
        let fields = eat_fields();
        let records = vec![
            record(
                "eat/ani_ramen_house.md",
                "Ani Ramen House",
                &[
                    ("status", scalar("to_try")),
                    ("category", scalar("Ramen")),
                    ("location", scalar("Clark")),
                ],
            ),
            record(
                "eat/bubble_tea.md",
                "Bubble Tea",
                &[
                    ("status", scalar("to_try")),
                    ("category", scalar("Bubble Tea")),
                    ("location", scalar("Cranford")),
                ],
            ),
            record(
                "eat/cafe.md",
                "Cafe",
                &[
                    ("status", scalar("liked")),
                    ("category", scalar("Ramen")),
                    ("location", scalar("Clark")),
                ],
            ),
            record(
                "eat/unknown.md",
                "Unknown",
                &[
                    ("status", scalar("nope")),
                    ("category", scalar("Ramen")),
                    ("location", scalar("Clark")),
                ],
            ),
        ];
        let grouping =
            group_records(&fields, Some("location"), None, &[], &records);
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            records.len(),
        );
        assert_eq!(
            join(&lines),
            "\
> [!records] 4 restaurants · 🔖 2 to try · 💚 1 liked · ⚠️ 1 needs a status
>
> - **🔖 To try** · 2
>   - [[eat/ani_ramen_house|Ani Ramen House]] — Ramen · Clark
>   - [[eat/bubble_tea|Bubble Tea]] — Cranford
> - **💚 Liked** · 1
>   - [[eat/cafe|Cafe]] — Ramen · Clark
> - **⚠️ Needs a status** · 1
>   - [[eat/unknown|Unknown]] — Ramen · Clark"
        );
        assert_eq!(
            grouping.groups[0].peek,
            grouping.groups[0]
                .members
                .iter()
                .take(3)
                .map(|record| record.title.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn podcasts_shaped_index_uses_icon_free_labels() {
        let fields = vec![
            choices("status", &[("queued", "Queued"), ("done", "Done")]),
            text("topic", true),
        ];
        let records = vec![
            record(
                "podcasts/practical_ai.md",
                "Practical AI",
                &[("status", scalar("queued")), ("topic", scalar("ai"))],
            ),
            record(
                "podcasts/corepy.md",
                "Core.py",
                &[("status", scalar("done")), ("topic", scalar("python"))],
            ),
        ];
        let grouping = group_records(&fields, None, None, &[], &records);
        let lines = render_callout(
            "podcasts",
            &nouns("podcast", "podcasts"),
            &fields,
            &grouping,
            None,
            records.len(),
        );
        assert_eq!(
            join(&lines),
            "\
> [!records] 2 podcasts · 1 queued · 1 done
>
> - **Queued** · 1
>   - [[podcasts/practical_ai|Practical AI]] — ai
> - **Done** · 1
>   - [[podcasts/corepy|Core.py]] — python"
        );
    }

    #[test]
    fn movies_shaped_flat_index_keeps_numeric_facets() {
        let fields = vec![number("year")];
        let records = vec![
            record("movies/dune.md", "Dune", &[("year", scalar("2021"))]),
            record("movies/heat.md", "Heat", &[("year", scalar("1995"))]),
        ];
        let grouping = group_records(&fields, None, None, &[], &records);
        let lines = render_callout(
            "movies",
            &nouns("movie", "movies"),
            &fields,
            &grouping,
            None,
            records.len(),
        );
        assert_eq!(
            join(&lines),
            "\
> [!records] 2 movies
>
> - [[movies/dune|Dune]] — 2021
> - [[movies/heat|Heat]] — 1995"
        );
    }

    #[test]
    fn tv_shaped_index_keeps_acronym_singular_and_plural() {
        let fields = vec![choices(
            "status",
            &[("to_watch", "To watch"), ("watched", "Watched")],
        )];
        let records = vec![record(
            "tv/severance.md",
            "Severance",
            &[("status", scalar("to_watch"))],
        )];
        let grouping = group_records(&fields, None, None, &[], &records);
        let lines = render_callout(
            "tv",
            &nouns("TV show", "TV shows"),
            &fields,
            &grouping,
            None,
            1,
        );
        assert!(join(&lines).starts_with("> [!records] 1 TV show · 1 to watch"));
        let two = vec![
            record(
                "tv/severance.md",
                "Severance",
                &[("status", scalar("to_watch"))],
            ),
            record("tv/silo.md", "Silo", &[("status", scalar("watched"))]),
        ];
        let grouping_two = group_records(&fields, None, None, &[], &two);
        let two_lines = render_callout(
            "tv",
            &nouns("TV show", "TV shows"),
            &fields,
            &grouping_two,
            None,
            two.len(),
        );
        assert!(join(&two_lines)
            .starts_with("> [!records] 2 TV shows · 1 to watch"));
    }

    #[test]
    fn malformed_member_keeps_filename_fallback_in_needs_status() {
        let fields = eat_fields();
        let records = vec![record("eat/mystery_spot.md", "mystery spot", &[])];
        let grouping =
            group_records(&fields, Some("location"), None, &[], &records);
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            1,
        );
        let text = join(&lines);
        assert!(text.contains("⚠️ 1 needs a status"));
        assert!(text.contains("[[eat/mystery_spot|mystery spot]]"));
        let two = vec![
            record("eat/mystery_spot.md", "mystery spot", &[]),
            record("eat/other_spot.md", "other spot", &[]),
        ];
        let grouping_two =
            group_records(&fields, Some("location"), None, &[], &two);
        let two_lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping_two,
            Some("location"),
            two.len(),
        );
        assert!(join(&two_lines).contains("⚠️ 2 need a status"));
    }

    #[test]
    fn hostile_title_and_facets_are_escaped() {
        let fields = vec![
            choices("status", &[("to_try", "🔖 To try")]),
            text("category", true),
        ];
        let records = vec![record(
            "eat/weird.md",
            "Foo | Bar [x]#^",
            &[
                ("status", scalar("to_try")),
                ("category", scalar("Ramen *x*")),
            ],
        )];
        let grouping = group_records(&fields, None, None, &[], &records);
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            None,
            1,
        );
        let text = join(&lines);
        assert!(text.contains("[[eat/weird|Foo Bar x]]"));
        assert!(text.contains(r"Ramen \*x\*"));
        assert!(!text.contains("|Foo |"));
    }

    #[test]
    fn lists_and_links_and_empty_facets() {
        let mut companions = link("companions");
        companions.list = true;
        let fields = vec![
            choices("status", &[("to_try", "To try")]),
            companions,
            text("notes", true),
        ];
        let records = vec![record(
            "eat/a.md",
            "A",
            &[
                ("status", scalar("to_try")),
                (
                    "companions",
                    IndexedFieldValue::List(vec![
                        "[[kelly|Kelly]]".to_owned(),
                        "Pat".to_owned(),
                    ]),
                ),
                ("notes", scalar("")),
            ],
        )];
        let grouping = group_records(
            &fields,
            None,
            None,
            &["companions".to_owned(), "notes".to_owned()],
            &records,
        );
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            None,
            1,
        );
        assert!(join(&lines).contains("[[eat/a|A]] — Kelly, Pat"));
        assert!(!join(&lines).contains("Kelly, Pat ·"));
    }

    #[test]
    fn a_facet_that_repeats_the_title_is_skipped() {
        let fields = vec![text("ask", true), text("answer", true)];
        let records = [
            ("question/a.md", "Why *now*?", "Why *now*?"),
            ("question/b.md", "Why later?", "Why later, exactly?"),
        ]
        .map(|(path, title, ask)| {
            record(
                path,
                title,
                &[("ask", scalar(ask)), ("answer", scalar("Because."))],
            )
        });
        for explicit in [vec![], vec!["ask".to_owned(), "answer".to_owned()]] {
            let grouping =
                group_records(&fields, None, None, &explicit, &records);
            let text = join(&render_callout(
                "question",
                &nouns("question", "questions"),
                &fields,
                &grouping,
                None,
                records.len(),
            ));
            assert!(
                text.contains(r"[[question/a|Why \*now\*?]] — Because."),
                "{text}"
            );
            assert!(
                text.contains("|Why later?]] — Why later, exactly? · Because."),
                "{text}"
            );
        }
    }

    #[test]
    fn grouped_rows_drop_the_repeated_location_facet() {
        let fields = eat_fields();
        let mut records = Vec::new();
        for index in 0..13 {
            let location = if index < 7 { "Clark" } else { "Cranford" };
            records.push(record(
                &format!("eat/place_{index:02}.md"),
                &format!("Place {index:02}"),
                &[
                    ("status", scalar("to_try")),
                    ("category", scalar("Ramen")),
                    ("location", scalar(location)),
                ],
            ));
        }
        let grouping =
            group_records(&fields, Some("location"), None, &[], &records);
        assert!(!grouping.groups[0].subgroups.is_empty());
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            records.len(),
        );
        let text = join(&lines);
        assert!(text.contains(">   - **Clark** · 7"));
        assert!(text.contains("[[eat/place_00|Place 00]] — Ramen\n"));
        assert!(!text.contains("Place 00]] — Ramen · Clark"));
    }

    #[test]
    fn explicit_facets_keep_location_on_grouped_rows() {
        let fields = eat_fields();
        let mut records = Vec::new();
        for index in 0..13 {
            let location = if index < 7 { "Clark" } else { "Cranford" };
            records.push(record(
                &format!("eat/place_{index:02}.md"),
                &format!("Place {index:02}"),
                &[
                    ("status", scalar("to_try")),
                    ("category", scalar("Ramen")),
                    ("location", scalar(location)),
                ],
            ));
        }
        let grouping = group_records(
            &fields,
            Some("location"),
            None,
            &["location".to_owned()],
            &records,
        );
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            records.len(),
        );
        assert!(join(&lines).contains("Place 00]] — Clark"));
    }

    #[test]
    fn path_tie_breaks_equal_titles() {
        let fields = vec![text("location", true)];
        let records = vec![
            record("eat/b.md", "Same", &[("location", scalar("Clark"))]),
            record("eat/a.md", "Same", &[("location", scalar("Clark"))]),
        ];
        let grouping = group_records(&fields, None, None, &[], &records);
        let lines = render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            None,
            2,
        );
        let text = join(&lines);
        let a = text.find("[[eat/a|Same]]").unwrap();
        let b = text.find("[[eat/b|Same]]").unwrap();
        assert!(a < b, "{text}");
    }

    #[test]
    fn first_insert_and_second_render_are_stable() {
        let fields = eat_fields();
        let grouping = group_records(&fields, Some("location"), None, &[], &[]);
        let text = "---\ntype: [[album]]\n---\n\n# Eat\n\nIntro.\n\n## Notes\n\n- hi\n";
        let plan = plan_index(
            "eat.md",
            Some(text),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(plan.state, IndexState::Missing);
        let after = plan.edit.as_ref().unwrap().after.clone();
        assert!(
            after.contains("## Records\n\n> [!records] No restaurants yet\n")
        );
        assert!(after.contains("## Notes\n"));
        let again = plan_index(
            "eat.md",
            Some(&after),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(again.state, IndexState::Current);
        assert!(again.edit.is_none());
    }

    #[test]
    fn moved_callout_stays_put_and_duplicates_heal() {
        let fields = eat_fields();
        let grouping = group_records(&fields, Some("location"), None, &[], &[]);
        let callout = join(&render_callout(
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
        ));
        let moved = format!(
            "---\n---\n\n# Eat\n\n## Notes\n\n- hi\n\n## Records\n\n{callout}\n"
        );
        let plan = plan_index(
            "eat.md",
            Some(&moved),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(plan.state, IndexState::Current);
        let dup = format!(
            "---\n---\n\n# Eat\n\n## Records\n\n{callout}\n\n## Notes\n\n## Records\n\n{callout}\n"
        );
        let healed = plan_index(
            "eat.md",
            Some(&dup),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(healed.state, IndexState::Stale);
        let after = &healed.edit.as_ref().unwrap().after;
        assert_eq!(after.matches("> [!records]").count(), 1);
        assert_eq!(after.matches("## Records").count(), 1);
        assert!(after.contains("## Notes"));
    }

    #[test]
    fn fences_bom_and_crlf_are_preserved() {
        let fields = eat_fields();
        let grouping = group_records(&fields, Some("location"), None, &[], &[]);
        let fenced = "---\n---\n\n```md\n> [!records] stale\n```\n\n# Eat\n";
        let plan = plan_index(
            "eat.md",
            Some(fenced),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(plan.state, IndexState::Missing);
        assert!(plan
            .edit
            .as_ref()
            .unwrap()
            .after
            .contains("```md\n> [!records] stale\n```"));
        let crlf = "\u{feff}---\r\n---\r\n\r\n# Eat\r\n";
        let plan = plan_index(
            "eat.md",
            Some(crlf),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        let after = &plan.edit.as_ref().unwrap().after;
        assert!(after.starts_with("\u{feff}---\r\n"));
        assert!(!after.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn incomplete_folder_or_missing_text_is_damaged() {
        let fields = eat_fields();
        let grouping = group_records(&fields, Some("location"), None, &[], &[]);
        let damaged = plan_index(
            "eat.md",
            Some("# Eat\n"),
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            false,
        );
        assert_eq!(damaged.state, IndexState::Damaged);
        assert!(damaged.edit.is_none());
        assert_eq!(damaged.findings[0].code, "album_index_damaged");
        let missing_text = plan_index(
            "eat.md",
            None,
            "eat",
            &nouns("restaurant", "restaurants"),
            &fields,
            &grouping,
            Some("location"),
            0,
            true,
        );
        assert_eq!(missing_text.state, IndexState::Damaged);
        assert!(missing_text.edit.is_none());
    }

    #[test]
    fn group_is_large_threshold_matches_contract() {
        assert!(!group_is_large(12));
        assert!(group_is_large(13));
    }

    #[test]
    fn hostile_plural_and_choice_labels_stay_on_one_inert_line() {
        let hostile_plural = "restaurants\n## Injected";
        let hostile_singular = "restaurant\n## Injected";
        let hostile_label =
            "To try\n## Injected [x](y) *bold* `code` [[link]] #tag";
        let fields = vec![choices("status", &[("to_try", hostile_label)])];
        let records =
            vec![record("eat/one.md", "One", &[("status", scalar("to_try"))])];
        let grouping = group_records(&fields, None, None, &[], &records);
        let hostile = nouns(hostile_singular, hostile_plural);
        let lines = render_callout(
            "eat",
            &hostile,
            &fields,
            &grouping,
            None,
            records.len(),
        );
        let head = lines.first().expect("head line");
        assert!(
            !head.contains('\n') && !head.contains('\r'),
            "header stays one physical line: {head:?}"
        );
        assert!(
            !join(&lines).contains("\n## Injected"),
            "no raw newline injection: {}",
            join(&lines)
        );
        assert!(
            head.contains("restaurant"),
            "normal singular text survives: {head}"
        );
        // Second render of the same bytes is a no-op: plan against the
        // installed text yields Current with no edit.
        let text = format!("# Eat\n\n{}\n", join(&lines));
        let regroup = group_records(&fields, None, None, &[], &records);
        let plan = plan_index(
            "eat.md",
            Some(&text),
            "eat",
            &hostile,
            &fields,
            &regroup,
            None,
            records.len(),
            true,
        );
        assert_eq!(plan.state, IndexState::Current);
        assert!(plan.edit.is_none());
        let empty = render_callout(
            "eat",
            &hostile,
            &fields,
            &group_records(&fields, None, None, &[], &[]),
            None,
            0,
        );
        let empty_head = empty.first().expect("empty head");
        assert!(
            !empty_head.contains('\n'),
            "empty-album plural is also inert: {empty_head:?}"
        );
    }

    #[test]
    fn tally_text_uses_singular_for_one_and_plural_otherwise() {
        let fields = eat_fields();
        let empty_grouping = group_records(&fields, None, None, &[], &[]);
        assert_eq!(
            tally_text(&nouns("restaurant", "restaurants"), &empty_grouping, 0),
            "No restaurants yet"
        );
        let one = vec![record("eat/one.md", "One", &[])];
        let one_grouping = group_records(&fields, None, None, &[], &one);
        assert!(tally_text(
            &nouns("restaurant", "restaurants"),
            &one_grouping,
            1
        )
        .starts_with("1 restaurant"));
        assert!(tally_text(
            &nouns("restaurant", "restaurants"),
            &one_grouping,
            1
        )
        .contains("⚠️ 1 needs a status"));
        let two = vec![
            record("eat/one.md", "One", &[]),
            record("eat/two.md", "Two", &[]),
        ];
        let two_grouping = group_records(&fields, None, None, &[], &two);
        let two_tally =
            tally_text(&nouns("restaurant", "restaurants"), &two_grouping, 2);
        assert!(two_tally.starts_with("2 restaurants"));
        assert!(two_tally.contains("⚠️ 2 need a status"));
        let acronym_one = vec![record(
            "tv/severance.md",
            "Severance",
            &[("status", scalar("to_watch"))],
        )];
        let tv_fields = vec![choices(
            "status",
            &[("to_watch", "To watch"), ("watched", "Watched")],
        )];
        let acronym_grouping =
            group_records(&tv_fields, None, None, &[], &acronym_one);
        assert!(tally_text(
            &nouns("TV show", "TV shows"),
            &acronym_grouping,
            1
        )
        .starts_with("1 TV show"));
        let irregular = vec![record("people/ada.md", "Ada", &[])];
        let irregular_grouping =
            group_records(&fields, None, None, &[], &irregular);
        assert!(
            tally_text(&nouns("person", "people"), &irregular_grouping, 1)
                .starts_with("1 person")
        );
        assert!(
            tally_text(&nouns("person", "people"), &irregular_grouping, 1)
                .contains("⚠️ 1 needs a status")
        );
    }

    fn outline_fields() -> Vec<RecordField> {
        vec![
            choices("status", &[("seed", "🌱 Seed"), ("done", "✅ Done")]),
            choices(
                "section",
                &[
                    ("intro", "🪝 Intro"),
                    ("empty", "🕳️ Empty"),
                    ("what", "🧱 What is SASE?"),
                    ("future", "🔮 Future Work"),
                ],
            ),
            text("claim", true),
        ]
    }

    fn nested_section() -> (RecordField, ChoiceOutline) {
        let field = RecordField {
            key: "section".to_owned(),
            label: "Section".to_owned(),
            kind: FieldKind::Choices(vec![
                RecordChoice {
                    value: "child".to_owned(),
                    label: "📦 Child".to_owned(),
                    parent: Some("branch".to_owned()),
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "root_two".to_owned(),
                    label: "🪝 Root Two".to_owned(),
                    parent: None,
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "leaf".to_owned(),
                    label: "🍃 Leaf".to_owned(),
                    parent: Some("child".to_owned()),
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "branch".to_owned(),
                    label: "🧱 Branch".to_owned(),
                    parent: None,
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "empty_child".to_owned(),
                    label: "🕳️ Empty child".to_owned(),
                    parent: Some("branch".to_owned()),
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "root_one".to_owned(),
                    label: "🔮 Root One".to_owned(),
                    parent: None,
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
            ]),
            required: false,
            list: false,
            default: None,
            suggest: false,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        };
        let FieldKind::Choices(choices) = &field.kind else {
            unreachable!();
        };
        let outline = ChoiceOutline::build("section", choices, false)
            .expect("valid outline");
        (field, outline)
    }

    fn outline_records() -> Vec<GroupingRecord> {
        vec![
            record(
                "zettel/why_a_tui.md",
                "Why a TUI",
                &[
                    ("status", scalar("seed")),
                    ("section", scalar("what")),
                    ("claim", scalar("Terminals")),
                ],
            ),
            record(
                "zettel/what_came_before.md",
                "What Came Before",
                &[
                    ("status", scalar("seed")),
                    ("section", scalar("intro")),
                    ("claim", scalar("I went through")),
                ],
            ),
            record(
                "zettel/loose.md",
                "Loose Note",
                &[("status", scalar("done")), ("claim", scalar("Unfiled"))],
            ),
            record(
                "zettel/many.md",
                "sase is many abstractions",
                &[
                    ("status", scalar("seed")),
                    ("section", scalar("what")),
                    ("claim", scalar("Many")),
                ],
            ),
        ]
    }

    fn render_outline(
        index_group_by: Option<&str>,
        explicit_facets: &[String],
    ) -> String {
        let fields = outline_fields();
        let records = outline_records();
        let grouping = group_records(
            &fields,
            None,
            index_group_by,
            explicit_facets,
            &records,
        );
        join(&render_callout(
            "zettel",
            &nouns("zettel", "zettels"),
            &fields,
            &grouping,
            None,
            records.len(),
        ))
    }

    #[test]
    fn index_group_by_renders_section_headings_with_a_status_tally() {
        assert_eq!(
            render_outline(Some("section"), &[]),
            "\
> [!records] 4 zettels · 🌱 3 seed · ✅ 1 done
>
> - **🪝 Intro** · 1
>   - [[zettel/what_came_before|What Came Before]] — 🌱 Seed · I went through
> - **🧱 What is SASE?** · 2
>   - [[zettel/many|sase is many abstractions]] — 🌱 Seed · Many
>   - [[zettel/why_a_tui|Why a TUI]] — 🌱 Seed · Terminals
> - **⚠️ Needs section** · 1
>   - [[zettel/loose|Loose Note]] — ✅ Done · Unfiled"
        );
    }

    #[test]
    fn index_group_by_renders_outline_preorder_and_inclusive_chapters() {
        let (section, outline) = nested_section();
        let mut fields = outline_fields();
        fields[1] = section;
        let records = vec![
            record(
                "zettel/root_two.md",
                "Root Two",
                &[("status", scalar("seed")), ("section", scalar("root_two"))],
            ),
            record(
                "zettel/branch.md",
                "Z Branch",
                &[("status", scalar("seed")), ("section", scalar("branch"))],
            ),
            record(
                "zettel/child.md",
                "A Child",
                &[("status", scalar("seed")), ("section", scalar("child"))],
            ),
            record(
                "zettel/leaf.md",
                "Leaf",
                &[("status", scalar("seed")), ("section", scalar("leaf"))],
            ),
            record(
                "zettel/root_one.md",
                "Root One",
                &[("status", scalar("seed")), ("section", scalar("root_one"))],
            ),
            record("zettel/loose.md", "Loose", &[("status", scalar("done"))]),
        ];
        let grouping = group_records_with_outlines(
            &fields,
            None,
            Some("section"),
            &[],
            &records,
            None,
            Some(&outline),
            None,
            None,
        );
        let actual = join(&render_callout(
            "zettel",
            &nouns("zettel", "zettels"),
            &fields,
            &grouping,
            None,
            records.len(),
        ));
        assert_eq!(
            actual,
            "\
> [!records] 6 zettels · 🌱 5 seed · ✅ 1 done
>
> - **🪝 Root Two** · 1
>   - [[zettel/root_two|Root Two]] — 🌱 Seed
> - **🧱 Branch** · 3
>   - [[zettel/branch|Z Branch]] — 🌱 Seed
>   - **📦 Child** · 2
>     - [[zettel/child|A Child]] — 🌱 Seed
>     - **🍃 Leaf** · 1
>       - [[zettel/leaf|Leaf]] — 🌱 Seed
> - **🔮 Root One** · 1
>   - [[zettel/root_one|Root One]] — 🌱 Seed
> - **⚠️ Needs section** · 1
>   - [[zettel/loose|Loose]] — ✅ Done"
        );
        assert!(!actual.contains("Empty child"));
        let branch = &grouping
            .index_headings
            .as_ref()
            .expect("outline headings")
            .groups[1];
        assert_eq!(branch.count, 1);
        assert_eq!(branch.inclusive_count, 3);
        assert_eq!(branch.depth, 0);
        assert_eq!(branch.children[0].inclusive_count, 2);
        assert_eq!(branch.children[0].depth, 1);
    }

    #[test]
    fn nested_index_by_subgroups_precede_outline_children() {
        let (section, outline) = nested_section();
        let mut fields = outline_fields();
        fields[1] = section;
        fields.push(text("location", true));
        let mut records: Vec<GroupingRecord> = (0..=LARGE_GROUP)
            .map(|index| {
                let place = if index % 2 == 0 { "Boston" } else { "Austin" };
                record(
                    &format!("zettel/branch_{index:02}.md"),
                    &format!("Branch {index:02}"),
                    &[
                        ("status", scalar("seed")),
                        ("section", scalar("branch")),
                        ("location", scalar(place)),
                    ],
                )
            })
            .collect();
        records.push(record(
            "zettel/child.md",
            "Child",
            &[
                ("status", scalar("seed")),
                ("section", scalar("child")),
                ("location", scalar("Boston")),
            ],
        ));
        let grouping = group_records_with_outlines(
            &fields,
            Some("location"),
            Some("section"),
            &[],
            &records,
            None,
            Some(&outline),
            None,
            None,
        );
        let rendered = join(&render_callout(
            "zettel",
            &nouns("zettel", "zettels"),
            &fields,
            &grouping,
            Some("location"),
            records.len(),
        ));
        let austin = rendered.find("**Austin**").expect("index subgroup");
        let boston = rendered.find("**Boston**").expect("index subgroup");
        let child = rendered.find("**📦 Child**").expect("child heading");
        assert!(austin < child && boston < child, "{rendered}");
        assert!(rendered.contains("**🧱 Branch** · 14"), "{rendered}");
        assert!(rendered.contains("**📦 Child** · 1"), "{rendered}");
    }

    #[test]
    fn held_outline_uses_the_flat_declared_order() {
        let invalid = RecordField {
            key: "section".to_owned(),
            label: "Section".to_owned(),
            kind: FieldKind::Choices(vec![
                RecordChoice {
                    value: "child".to_owned(),
                    label: "Child".to_owned(),
                    parent: Some("missing".to_owned()),
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
                RecordChoice {
                    value: "root".to_owned(),
                    label: "Root".to_owned(),
                    parent: None,
                    description: None,
                    rules: crate::native::records::ChoiceRules::default(),
                },
            ]),
            required: false,
            list: false,
            default: None,
            suggest: false,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        };
        let FieldKind::Choices(choices) = &invalid.kind else {
            unreachable!();
        };
        assert!(ChoiceOutline::build("section", choices, false).is_err());
        let records = vec![
            record("zettel/root.md", "Root", &[("section", scalar("root"))]),
            record("zettel/child.md", "Child", &[("section", scalar("child"))]),
        ];
        let flat = group_records_with_outlines(
            std::slice::from_ref(&invalid),
            None,
            Some("section"),
            &[],
            &records,
            None,
            None,
            None,
            None,
        );
        let actual = join(&render_callout(
            "zettel",
            &nouns("zettel", "zettels"),
            std::slice::from_ref(&invalid),
            &flat,
            None,
            records.len(),
        ));
        assert!(
            actual.find("**Child**").unwrap()
                < actual.find("**Root**").unwrap()
        );
        assert!(!actual.contains("**Child** · 2"));
    }

    #[test]
    fn index_group_by_with_explicit_facets_lists_exactly_those() {
        assert_eq!(
            render_outline(Some("section"), &["claim".to_owned()]),
            "\
> [!records] 4 zettels · 🌱 3 seed · ✅ 1 done
>
> - **🪝 Intro** · 1
>   - [[zettel/what_came_before|What Came Before]] — I went through
> - **🧱 What is SASE?** · 2
>   - [[zettel/many|sase is many abstractions]] — Many
>   - [[zettel/why_a_tui|Why a TUI]] — Terminals
> - **⚠️ Needs section** · 1
>   - [[zettel/loose|Loose Note]] — Unfiled"
        );
    }

    #[test]
    fn absent_index_group_by_and_status_keep_todays_bytes() {
        let today = render_outline(None, &[]);
        assert_eq!(
            today,
            "\
> [!records] 4 zettels · 🌱 3 seed · ✅ 1 done
>
> - **🌱 Seed** · 3
>   - [[zettel/many|sase is many abstractions]] — 🧱 What is SASE? · Many
>   - [[zettel/what_came_before|What Came Before]] — 🪝 Intro · I went through
>   - [[zettel/why_a_tui|Why a TUI]] — 🧱 What is SASE? · Terminals
> - **✅ Done** · 1
>   - [[zettel/loose|Loose Note]] — Unfiled"
        );
        assert_eq!(render_outline(Some("status"), &[]), today);
    }
}
