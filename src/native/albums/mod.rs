//! Album declaration parsing, vault registry, and read-only reports.

pub(crate) mod catalog;
pub(crate) mod cli;
pub(crate) mod create;
pub(crate) mod create_run;
pub(crate) mod grouping;
pub(crate) mod index;
pub(crate) mod output;
pub(crate) mod projection;
pub(crate) mod prose_align;
pub(crate) mod prose_binding;
pub(crate) mod prose_contract;
pub(crate) mod prose_plan;
pub(crate) mod prose_report;
pub(crate) mod prose_rules;
pub(crate) mod prose_story;
pub(crate) mod registry;
pub(crate) mod report;
pub(crate) mod sync;
pub(crate) mod tidy;
pub(crate) mod tracks;
pub(crate) mod tracks_sync;
pub(crate) mod update;
pub(crate) mod walk;
pub(crate) mod write;

/// Capabilities shared by album list/check and sync reports. Keep this list
/// in one place so clients can gate on the schema features either command
/// exposes.
pub(crate) const ALBUM_SCHEMA_CAPABILITIES_V1: &[&str] = &[
    "record_values_v1",
    "record_walk_v1",
    "record_walk_groups_v1",
    "album_tracks_v1",
    "album_subtracks_v1",
    "album_choice_descriptions_v1",
    "album_field_descriptions_v1",
    "album_track_numbers_v1",
    "record_batch_v1",
    "album_choice_rules_v1",
    "album_area_field_v1",
    "root_albums_v1",
    "album_root_field_v1",
];

pub(crate) use cli::{
    build_cli_check, build_cli_create, build_cli_list, build_cli_sync,
    build_cli_update,
};
pub(crate) use tidy::build_cli_tidy;

use prose_binding::ProseBlock;

use std::{collections::HashMap, path::Path};

use serde_yaml::{Mapping, Value};

use crate::native::{
    capture_language::is_route_token,
    notebooks::{scan::derive_title, snapshot::first_alias},
    projects::{
        frontmatter_is_album, frontmatter_top_level_value, parse_frontmatter,
        trim_yaml_scalar, Frontmatter,
    },
    records::{
        choice_outline::{ChoiceOutline, OutlineProblem},
        schema::{
            description_is_invalid_sentinel, parse_album_record_schema,
            AlbumRecordSchemaParse, FieldKind, RecordDiagnostic, RecordType,
            DESCRIPTION_AIM, DESCRIPTION_LIMIT,
        },
    },
};

const SUMMARY_LIMIT: usize = 140;
const RESERVED_ALBUM_STEMS: &[&str] = &["done", "ref"];

macro_rules! define_album_frontmatter_keys {
    ($($variant:ident => $key:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum AlbumFrontmatterKey {
            $($variant,)+
        }

        impl AlbumFrontmatterKey {
            fn as_str(self) -> &'static str {
                let key = match self {
                    $(Self::$variant => $key,)+
                };
                debug_assert!(ALBUM_FRONTMATTER_KEYS.contains(&key));
                key
            }
        }

        /// Album-specific top-level keys consumed by the album declaration reader.
        pub(crate) const ALBUM_FRONTMATTER_KEYS: &[&str] = &[$($key,)+];
    };
}

define_album_frontmatter_keys! {
    Parent => "parent",
    Emoji => "emoji",
    Created => "created",
    IndexBy => "index_by",
    WalkBy => "walk_by",
    IndexGroupBy => "index_group_by",
    Summary => "summary",
    Title => "title",
    Record => "record",
    IndexFacets => "index_facets",
    Tracks => "tracks",
    Prose => "prose",
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlbumIssueSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumFinding {
    pub(crate) code: &'static str,
    pub(crate) severity: AlbumIssueSeverity,
    pub(crate) path: String,
    pub(crate) line_number: Option<usize>,
    pub(crate) key_path: Option<String>,
    pub(crate) message: String,
    pub(crate) suggestions: Vec<String>,
}

/// The album's frontmatter `title` key, decoded from its own span only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FrontmatterTitle {
    /// No top-level `title` key.
    Absent,
    /// A one-line, nonblank YAML string, trimmed.
    Valid(String),
    /// The key is present but blank, multi-line, not a string, or not
    /// parseable; readers fall back to the H1, alias, or stem title.
    Invalid,
}

/// The album's optional top-level `tracks:` key: which Choices fields mint
/// stored track pages. `Default` (absent or `true`) tracks every Choices
/// field in schema order; `Off` (`false`) tracks none; `Listed` tracks the
/// named fields in schema order; `Invalid` holds all tracks until fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrackSelection {
    Default,
    Listed(Vec<String>),
    Off,
    Invalid,
}

/// Effective per-field outline state for a Choices field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OutlineStatus {
    /// No parent is declared; the field reads flat in declared order.
    Flat,
    /// A valid nested outline.
    Outlined(ChoiceOutline),
    /// An invalid outline; tracks for this field are held.
    Held { problems: Vec<OutlineProblem> },
}

/// Semantic authored `walk_by` selection used by fingerprinting and update
/// planning, distinguishing `walk_by: false` (`Disabled`) from omitted/invalid
/// (`Absent`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum WalkBySelection {
    #[default]
    Absent,
    Disabled,
    Field(String),
}

impl WalkBySelection {
    pub(crate) fn field_name(&self) -> Option<&str> {
        match self {
            Self::Field(name) => Some(name.as_str()),
            Self::Absent | Self::Disabled => None,
        }
    }
}

/// Authored state of the top-level `walk_by:` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WalkByAuthored {
    Absent,
    Disabled,
    Field(String),
    Invalid,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlbumDeclaration {
    pub(crate) path: String,
    pub(crate) stem: String,
    /// Display title: a valid frontmatter `title` wins, else the first H1
    /// before a bullet or `##`, the first alias, then the humanized stem.
    pub(crate) title: String,
    /// How the frontmatter `title` key decoded, so tidy can tell an absent
    /// key from an unusable one.
    pub(crate) title_key: FrontmatterTitle,
    pub(crate) emoji: Option<String>,
    pub(crate) summary: Option<String>,
    pub(crate) parent: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) index_by: Option<String>,
    /// Authored valid walk grouping field: a declared single-value choices or
    /// area key, or `None` when the key is absent, `false`, or invalid.
    pub(crate) walk_by: Option<String>,
    /// Whether a top-level `walk_by` key is present, including `false` and
    /// invalid authored values whose authored field is `None`.
    pub(crate) walk_by_authored: bool,
    /// Detailed authored state of the top-level `walk_by` key.
    pub(crate) walk_by_state: WalkByAuthored,
    /// Effective `[!records]` heading field: a declared non-list choices
    /// key, or `None` when the key is absent or invalid. Only the index
    /// headings read it; the tally, `groups`, and the catalog chip stay on
    /// the auto-picked status field.
    pub(crate) index_group_by: Option<String>,
    pub(crate) index_facets: Vec<String>,
    /// Effective track field selection from the optional top-level
    /// `tracks:` key. `Invalid` (or an invalid album) holds all tracks:
    /// nothing is created, updated, or deleted until fixed.
    pub(crate) tracks: TrackSelection,
    /// Whether a top-level `tracks:` key is present, including invalid
    /// authored values whose effective selection holds tracks.
    pub(crate) tracks_authored: bool,
    /// The optional top-level `prose:` block, usable or not. `None` means
    /// the album is not bound and behaves exactly as if the key didn't
    /// exist.
    pub(crate) prose: Option<ProseBlock>,
    /// Physical 1-based line of the `record:` key, when present.
    pub(crate) record_line: Option<usize>,
    /// Physical 1-based lines for schema field keys, keyed by field name.
    pub(crate) schema_field_lines: HashMap<String, usize>,
    /// Noun and folder claims survive schema failure so discovery can still
    /// suppress a matching legacy config kind.
    pub(crate) noun_claim: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) plural: Option<String>,
    pub(crate) record_type: Option<RecordType>,
    pub(crate) schema_diagnostic: Option<RecordDiagnostic>,
    pub(crate) findings: Vec<AlbumFinding>,
    /// Effective outline state per Choices field key.
    pub(crate) outlines: HashMap<String, OutlineStatus>,
}

impl AlbumDeclaration {
    /// Effective outline for walk/index/completion/track consumers: `Some`
    /// only when the field carries a valid nested outline. Held and flat
    /// fields read as flat in declared order.
    #[allow(dead_code)]
    pub(crate) fn effective_outline(
        &self,
        field_key: &str,
    ) -> Option<&ChoiceOutline> {
        match self.outlines.get(field_key) {
            Some(OutlineStatus::Outlined(outline)) if outline.has_nesting() => {
                Some(outline)
            }
            _ => None,
        }
    }

    /// True when the field's outline is held (invalid).
    pub(crate) fn is_outline_held(&self, field_key: &str) -> bool {
        matches!(
            self.outlines.get(field_key),
            Some(OutlineStatus::Held { .. })
        )
    }

    /// Semantic authored `walk_by` selection for fingerprinting and update planning.
    pub(crate) fn walk_by_selection(&self) -> WalkBySelection {
        match &self.walk_by_state {
            WalkByAuthored::Field(name) => WalkBySelection::Field(name.clone()),
            WalkByAuthored::Disabled => WalkBySelection::Disabled,
            WalkByAuthored::Absent | WalkByAuthored::Invalid => {
                WalkBySelection::Absent
            }
        }
    }

    /// Whether the album declaration has root-album identity shape (`parent`
    /// targeting the vault root with a required scalar `area` or `root` field).
    pub(crate) fn is_root_album_candidate(&self) -> bool {
        self.parent.as_deref().is_some_and(
            crate::native::records::area::parent_raw_targets_vault_root,
        ) && self.identity_field().is_some()
    }

    /// Resolve effective walk field and origin (`authored`, `root_default`,
    /// `disabled`, or `none`) given whether the album is a confirmed root album.
    pub(crate) fn resolve_effective_walk(
        &self,
        is_root_album: bool,
    ) -> (Option<&str>, &'static str) {
        match &self.walk_by_state {
            WalkByAuthored::Field(field) => (Some(field.as_str()), "authored"),
            WalkByAuthored::Disabled => (None, "disabled"),
            WalkByAuthored::Absent => match self.identity_field() {
                Some(key) if is_root_album => (Some(key), "root_default"),
                _ => (None, "none"),
            },
            WalkByAuthored::Invalid => (None, "none"),
        }
    }

    /// The one field that files a root album's records: `area` or `root`.
    fn identity_field(&self) -> Option<&'static str> {
        use crate::native::records::{area, root};
        let record_type = self.record_type.as_ref()?;
        if area::has_identity_area(record_type) {
            Some("area")
        } else {
            root::has_identity_root(record_type).then_some(root::ROOT_FIELD)
        }
    }

    /// Effective walk grouping field from this declaration alone (applying
    /// the automatic `area` or `root` default for root-album declarations).
    pub(crate) fn effective_walk_field(&self) -> Option<&str> {
        self.resolve_effective_walk(self.is_root_album_candidate())
            .0
    }
}

/// Parse one type-recognized album note. `relative_path` is the vault-relative
/// path, while every schema diagnostic still carries that source path and its
/// physical 1-based line.
pub(crate) fn parse_album_declaration(
    relative_path: &Path,
    contents: &str,
) -> Option<AlbumDeclaration> {
    let frontmatter = parse_frontmatter(contents)?;
    if !frontmatter_is_album(&frontmatter) {
        return None;
    }

    let path = relative_path.to_string_lossy().replace('\\', "/");
    let stem = relative_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_owned();
    let mut findings = Vec::new();
    if !valid_album_stem(&stem) {
        findings.push(finding(
            "album_stem_invalid",
            AlbumIssueSeverity::Error,
            &path,
            None,
            None,
            format!(
                "album stem {stem:?} must be a lower-case capture route and cannot be a reserved folder"
            ),
        ));
    }

    let parent = top_level_string(&frontmatter, AlbumFrontmatterKey::Parent);
    let emoji = top_level_string(&frontmatter, AlbumFrontmatterKey::Emoji);
    let created = top_level_string(&frontmatter, AlbumFrontmatterKey::Created);
    let index_by = top_level_string(&frontmatter, AlbumFrontmatterKey::IndexBy);
    let (walk_by_key, walk_by_line) = frontmatter_walk_by(&frontmatter);
    let walk_by_authored = !matches!(walk_by_key, RawWalkBy::Absent);
    let walk_by_raw = walk_by_key.valid_name();
    let (index_group_key, index_group_line) =
        frontmatter_selector(&frontmatter, AlbumFrontmatterKey::IndexGroupBy);
    let index_group_raw = index_group_key.valid_name();
    let summary = decode_summary(&frontmatter);
    let (title_key, title_line) = frontmatter_title(&frontmatter);
    let title = match &title_key {
        FrontmatterTitle::Valid(title) => title.clone(),
        FrontmatterTitle::Absent | FrontmatterTitle::Invalid => {
            let aliases = first_alias(contents);
            derive_title(contents, aliases.as_deref(), &stem)
        }
    };
    if title_key == FrontmatterTitle::Invalid {
        findings.push(finding(
            "album_title_invalid",
            AlbumIssueSeverity::Warning,
            &path,
            title_line,
            Some("title".to_owned()),
            "frontmatter title must be one nonblank line; using the H1, alias, or stem title",
        ));
    }
    for (code, message, line) in
        summary_findings(summary.as_deref(), &frontmatter)
    {
        findings.push(finding(
            code,
            AlbumIssueSeverity::Warning,
            &path,
            line,
            Some("summary".to_owned()),
            message,
        ));
    }

    let line_by_path = key_line_map(&frontmatter);
    let schema_field_lines = line_by_path
        .iter()
        .filter_map(|(path, line)| {
            path.strip_prefix("record.fields.")
                .map(|field| (field.to_owned(), *line))
        })
        .collect();
    let record_section = key_section(&frontmatter, AlbumFrontmatterKey::Record);
    let record_section_line =
        record_section.as_ref().map(|section| section.line_number);
    let record_line = record_section_line.unwrap_or(2);
    let (record_value, record_parse_error, recovered_noun) =
        match record_section {
            None => (None, None, None),
            Some(section) => match serde_yaml::from_str::<Value>(&section.yaml)
            {
                Ok(Value::Mapping(root)) => (
                    mapping_get(&root, "record").cloned(),
                    None,
                    recover_noun_from_yaml(&section.yaml),
                ),
                Ok(value) => {
                    (Some(value), None, recover_noun_from_yaml(&section.yaml))
                }
                Err(error) => {
                    let line = error
                        .location()
                        .map(|location| {
                            section.line_number + location.line() - 1
                        })
                        .unwrap_or(section.line_number);
                    let diagnostic = RecordDiagnostic::album(
                    relative_path,
                    line,
                    "record",
                    None,
                    crate::native::records::schema::RecordDiagnosticCode::InvalidYaml,
                    format!("could not parse record schema YAML: {error}"),
                );
                    (
                        None,
                        Some(diagnostic),
                        recover_noun_from_yaml(&section.yaml),
                    )
                }
            },
        };

    let parsed_schema = if let Some(diagnostic) = record_parse_error {
        AlbumRecordSchemaParse {
            noun_claim: recovered_noun,
            label: None,
            plural: None,
            record_type: None,
            diagnostic: Some(diagnostic),
            warnings: Vec::new(),
        }
    } else {
        parse_album_record_schema(
            record_value.as_ref(),
            relative_path,
            &stem,
            emoji.clone(),
            &line_by_path,
            record_line,
        )
    };

    if frontmatter_top_level_value(
        &frontmatter,
        AlbumFrontmatterKey::IndexBy.as_str(),
    )
    .is_some()
        && index_by.is_none()
    {
        findings.push(finding(
            "album_schema_invalid",
            AlbumIssueSeverity::Error,
            &path,
            line_by_path.get("index_by").copied(),
            Some("index_by".to_owned()),
            "index_by must be a non-empty field name".to_owned(),
        ));
    }
    if let RawWalkBy::Invalid { is_true_bool } = walk_by_key {
        let message = if is_true_bool {
            "walk_by must be a non-empty field name or false"
        } else {
            "walk_by must be a non-empty field name"
        };
        findings.push(finding(
            "album_walk_by_invalid",
            AlbumIssueSeverity::Warning,
            &path,
            walk_by_line.or_else(|| line_by_path.get("walk_by").copied()),
            Some("walk_by".to_owned()),
            message.to_owned(),
        ));
    }
    if matches!(index_group_key, FrontmatterSelector::Invalid) {
        findings.push(finding(
            "album_index_group_by_invalid",
            AlbumIssueSeverity::Warning,
            &path,
            index_group_line
                .or_else(|| line_by_path.get("index_group_by").copied()),
            Some("index_group_by".to_owned()),
            "index_group_by must be a non-empty field name".to_owned(),
        ));
    }
    let mut index_facets = match parse_top_level_list(
        &frontmatter,
        AlbumFrontmatterKey::IndexFacets,
    ) {
        Ok(Some(facets)) => facets,
        Ok(None) => Vec::new(),
        Err(message) => {
            findings.push(finding(
                "album_schema_invalid",
                AlbumIssueSeverity::Error,
                &path,
                line_by_path.get("index_facets").copied(),
                Some("index_facets".to_owned()),
                message,
            ));
            Vec::new()
        }
    };
    if index_facets.len() > 3 {
        findings.push(finding(
            "album_schema_invalid",
            AlbumIssueSeverity::Error,
            &path,
            line_by_path.get("index_facets").copied(),
            Some("index_facets".to_owned()),
            "index_facets may contain at most three field names".to_owned(),
        ));
        index_facets.truncate(3);
    }
    if let Some(diagnostic) = parsed_schema.diagnostic.as_ref() {
        findings.push(schema_finding(&path, diagnostic));
    }
    for warning in &parsed_schema.warnings {
        findings.push(schema_warning(&path, warning));
    }
    if let Some(record_type) = parsed_schema.record_type.as_ref() {
        if let Some(index_by) = index_by.as_deref()
            && record_type.field(index_by).is_none()
        {
            findings.push(finding(
                "album_index_field_unknown",
                AlbumIssueSeverity::Error,
                &path,
                line_by_path.get("index_by").copied(),
                Some("index_by".to_owned()),
                format!("index_by names undeclared field {index_by:?}"),
            ));
        }
        for facet in &index_facets {
            if record_type.field(facet).is_none() {
                findings.push(finding(
                    "album_index_field_unknown",
                    AlbumIssueSeverity::Error,
                    &path,
                    line_by_path
                        .get(&format!("index_facets.{facet}"))
                        .copied()
                        .or_else(|| line_by_path.get("index_facets").copied()),
                    Some(format!("index_facets.{facet}")),
                    format!("index_facets names undeclared field {facet:?}"),
                ));
            }
        }
    }

    let walk_by = effective_selector(
        walk_by_raw.as_deref(),
        parsed_schema.record_type.as_ref(),
        &SelectorCodes {
            key: "walk_by",
            unknown: "album_walk_field_unknown",
            not_choices: "album_walk_by_not_choices",
            allow_notes: true,
        },
        &path,
        &line_by_path,
        &mut findings,
    );
    let walk_by_state = match (&walk_by_key, &walk_by) {
        (RawWalkBy::Absent, _) => WalkByAuthored::Absent,
        (RawWalkBy::Disabled, _) => WalkByAuthored::Disabled,
        (RawWalkBy::Invalid { .. }, _) => WalkByAuthored::Invalid,
        (RawWalkBy::Field(_), Some(valid)) => {
            WalkByAuthored::Field(valid.clone())
        }
        (RawWalkBy::Field(_), None) => WalkByAuthored::Invalid,
    };
    let index_group_by = effective_selector(
        index_group_raw.as_deref(),
        parsed_schema.record_type.as_ref(),
        &SelectorCodes {
            key: "index_group_by",
            unknown: "album_index_group_field_unknown",
            not_choices: "album_index_group_by_not_choices",
            allow_notes: false,
        },
        &path,
        &line_by_path,
        &mut findings,
    );
    let (tracks, tracks_authored) = parse_tracks_selection(
        &frontmatter,
        &path,
        &line_by_path,
        parsed_schema.record_type.as_ref(),
        &mut findings,
    );

    let prose = prose_binding::parse_prose_block(
        &frontmatter,
        &path,
        &line_by_path,
        parsed_schema.record_type.as_ref(),
        &mut findings,
    );

    let outlines = build_outlines(parsed_schema.record_type.as_ref());
    let mut outline_findings_list = outline_invalid_findings(
        &path,
        parsed_schema.record_type.as_ref(),
        &outlines,
        &line_by_path,
    );

    let mut declaration = AlbumDeclaration {
        path,
        stem,
        title,
        title_key,
        emoji,
        summary,
        parent,
        created,
        index_by,
        walk_by,
        walk_by_authored,
        walk_by_state,
        index_group_by,
        index_facets,
        tracks,
        tracks_authored,
        prose,
        record_line: record_section_line,
        schema_field_lines,
        noun_claim: parsed_schema.noun_claim,
        label: parsed_schema.label,
        plural: parsed_schema.plural,
        record_type: parsed_schema.record_type,
        schema_diagnostic: parsed_schema.diagnostic,
        findings,
        outlines,
    };
    declaration.findings.append(&mut outline_findings_list);
    declaration
        .findings
        .extend(track_key_findings(&declaration, &line_by_path));
    declaration
        .findings
        .extend(description_findings(&declaration, &line_by_path));
    Some(declaration)
}

/// Decode the optional top-level `tracks:` key from its own span: the first
/// column-0 `tracks:` line plus any indented or blank continuation lines up
/// to the next column-0 non-blank line, parsed as a one-key mapping.
/// Absent means every Choices field; `true` means the same explicitly;
/// `false` tracks none; a list names tracked fields; anything else holds
/// tracks until fixed. Entries naming an undeclared or non-Choices field
/// warn for that entry while the valid entries still apply.
fn parse_tracks_selection(
    frontmatter: &Frontmatter<'_>,
    path: &str,
    line_by_path: &HashMap<String, usize>,
    record_type: Option<&RecordType>,
    findings: &mut Vec<AlbumFinding>,
) -> (TrackSelection, bool) {
    let key = AlbumFrontmatterKey::Tracks.as_str();
    let Some(start) = frontmatter.lines.iter().position(|line| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'))
    }) else {
        return (TrackSelection::Default, false);
    };
    let mut end = start + 1;
    while end < frontmatter.lines.len() {
        let line = frontmatter.lines[end];
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            break;
        }
        end += 1;
    }
    let yaml = frontmatter.lines[start..end].join("\n");
    let key_line = line_by_path.get(key).copied().or(Some(start + 2));
    let value = match serde_yaml::from_str::<Value>(&yaml) {
        Ok(Value::Mapping(mapping)) => mapping_get(&mapping, key).cloned(),
        _ => None,
    };
    match value {
        None => {
            findings.push(tracks_invalid_finding(path, key_line));
            (TrackSelection::Invalid, true)
        }
        Some(Value::Bool(true)) => (TrackSelection::Default, true),
        Some(Value::Bool(false)) => (TrackSelection::Off, true),
        Some(Value::Sequence(items)) => {
            let mut listed = Vec::with_capacity(items.len());
            for item in &items {
                match item.as_str() {
                    Some(name) if !name.trim().is_empty() => {
                        listed.push(name.to_owned());
                    }
                    _ => {
                        findings.push(tracks_invalid_finding(path, key_line));
                        return (TrackSelection::Invalid, true);
                    }
                }
            }
            let Some(record_type) = record_type else {
                return (TrackSelection::Listed(listed), true);
            };
            let mut valid = Vec::with_capacity(listed.len());
            for key in listed {
                match record_type.field(&key) {
                    None => findings.push(finding(
                        "album_tracks_invalid",
                        AlbumIssueSeverity::Warning,
                        path,
                        line_by_path
                            .get(&format!("tracks.{key}"))
                            .copied()
                            .or(key_line),
                        Some(format!("tracks.{key}")),
                        format!("tracks names undeclared field {key:?}"),
                    )),
                    Some(field)
                        if !matches!(&field.kind, FieldKind::Choices(_)) =>
                    {
                        findings.push(finding(
                            "album_tracks_invalid",
                            AlbumIssueSeverity::Warning,
                            path,
                            line_by_path
                                .get(&format!("tracks.{key}"))
                                .copied()
                                .or(key_line),
                            Some(format!("tracks.{key}")),
                            format!(
                                "tracks entry {key:?} must name a choices field"
                            ),
                        ));
                    }
                    Some(_) => valid.push(key),
                }
            }
            (TrackSelection::Listed(valid), true)
        }
        Some(_) => {
            findings.push(tracks_invalid_finding(path, key_line));
            (TrackSelection::Invalid, true)
        }
    }
}

/// One `album_tracks_invalid` warning for a `tracks:` value that is neither
/// `true`, `false`, nor a list of field names. The album's tracks are held
/// until fixed.
fn tracks_invalid_finding(path: &str, key_line: Option<usize>) -> AlbumFinding {
    finding(
        "album_tracks_invalid",
        AlbumIssueSeverity::Warning,
        path,
        key_line,
        Some("tracks".to_owned()),
        "tracks must be true, false, or a list of choices field names"
            .to_owned(),
    )
}

/// Build the effective per-field outline state: one [`ChoiceOutline`]
/// per Choices field, or a held state when the outline is invalid.
fn build_outlines(
    record_type: Option<&RecordType>,
) -> HashMap<String, OutlineStatus> {
    let mut outlines = HashMap::new();
    let Some(record_type) = record_type else {
        return outlines;
    };
    for field in &record_type.fields {
        let FieldKind::Choices(choices) = &field.kind else {
            continue;
        };
        // Outline validation runs for every Choices field, including list
        // fields (any parent holds) and flat fields (no parents: Flat).
        match ChoiceOutline::build(&field.key, choices, field.list) {
            Ok(outline) => {
                if outline.has_nesting() {
                    outlines.insert(
                        field.key.clone(),
                        OutlineStatus::Outlined(outline),
                    );
                } else {
                    outlines.insert(field.key.clone(), OutlineStatus::Flat);
                }
            }
            Err(problems) => {
                outlines.insert(
                    field.key.clone(),
                    OutlineStatus::Held { problems },
                );
            }
        }
    }
    outlines
}

/// One `album_choice_parent_invalid` warning per outline problem. The
/// `key_path` names the offending `parent` sub-key with the physical line
/// when known. Every message names the case and the fix, and suggests the
/// authoring convention "declare each child under its parent".
fn outline_invalid_findings(
    path: &str,
    record_type: Option<&RecordType>,
    outlines: &HashMap<String, OutlineStatus>,
    line_by_path: &HashMap<String, usize>,
) -> Vec<AlbumFinding> {
    let mut out = Vec::new();
    let Some(record_type) = record_type else {
        return out;
    };
    // Other fields' keys for the cross-field hint.
    let mut keys_by_field: HashMap<&str, Vec<&str>> = HashMap::new();
    for field in &record_type.fields {
        if let FieldKind::Choices(choices) = &field.kind {
            keys_by_field.insert(
                field.key.as_str(),
                choices.iter().map(|choice| choice.value.as_str()).collect(),
            );
        }
    }
    for field in &record_type.fields {
        let FieldKind::Choices(_) = &field.kind else {
            continue;
        };
        let Some(OutlineStatus::Held { problems }) = outlines.get(&field.key)
        else {
            continue;
        };
        // Deduplicate cycle reports that share the same chain shape is
        // handled in ChoiceOutline; emit one finding per problem here.
        for problem in problems {
            let (key, message) = match problem {
                OutlineProblem::UnknownParent { key, parent } => {
                    let mut message = format!(
                        "choice {key:?} names unknown parent {parent:?} in field {:?}; declare each child under its parent",
                        field.key
                    );
                    // Hint when another field declares the key.
                    for (other_key, keys) in &keys_by_field {
                        if *other_key != field.key.as_str()
                            && keys.contains(&parent.as_str())
                        {
                            message = format!(
                                "choice {key:?} names unknown parent {parent:?} in field {:?} (field {other_key:?} declares {parent:?}; parents stay in one field); declare each child under its parent",
                                field.key
                            );
                            break;
                        }
                    }
                    (key.clone(), message)
                }
                OutlineProblem::SelfParent { key } => (
                    key.clone(),
                    format!(
                        "choice {key:?} cannot be its own parent in field {:?}; declare each child under its parent",
                        field.key
                    ),
                ),
                OutlineProblem::Cycle { chain } => {
                    // Find one member key for the key_path (first member).
                    let key = chain.first().cloned().unwrap_or_default();
                    (
                        key,
                        format!(
                            "choice outline in field {:?} has a cycle {}; parents must form a tree; declare each child under its parent",
                            field.key,
                            chain.join(" → "),
                        ),
                    )
                }
                OutlineProblem::ListField { key } => (
                    key.clone(),
                    format!(
                        "choice {key:?} in field {:?} names a parent but outlines need a single-value field (list: true cannot nest); declare each child under its parent",
                        field.key
                    ),
                ),
                OutlineProblem::NonStringParent { key, kind } => (
                    key.clone(),
                    format!(
                        "choice {key:?} parent in field {:?} must be a string; got {kind}; declare each child under its parent",
                        field.key
                    ),
                ),
                OutlineProblem::TooDeep { key, chain } => (
                    key.clone(),
                    format!(
                        "choice {key:?} in field {:?} exceeds the depth cap of {} ({}); keep outlines to 2–3 levels; declare each child under its parent",
                        field.key,
                        crate::native::records::choice_outline::MAX_OUTLINE_DEPTH,
                        chain.join(" → "),
                    ),
                ),
            };
            let key_path =
                format!("record.fields.{}.values.{key}.parent", field.key);
            // Cycle findings point at the first member's parent sub-key;
            // fall back to the choice key and then the field line.
            let choice_path =
                format!("record.fields.{}.values.{key}", field.key);
            let line = line_by_path
                .get(&key_path)
                .copied()
                .or_else(|| line_by_path.get(&choice_path).copied())
                .or_else(|| {
                    // Flow-style values lines are skipped by key_line_map;
                    // fall back to the field key line.
                    line_by_path
                        .get(&format!("record.fields.{}", field.key))
                        .copied()
                });
            out.push(finding(
                "album_choice_parent_invalid",
                AlbumIssueSeverity::Warning,
                path,
                line,
                Some(key_path),
                message,
            ));
        }
    }
    out
}

/// Choice and field description warnings. Missing choice descriptions are one
/// finding per Choices field; missing field descriptions are one finding per
/// album. Long and invalid descriptions are one finding per offending choice
/// or field. None of these findings are errors.
fn description_findings(
    declaration: &AlbumDeclaration,
    line_by_path: &HashMap<String, usize>,
) -> Vec<AlbumFinding> {
    let Some(record_type) = declaration.record_type.as_ref() else {
        return Vec::new();
    };
    let path = &declaration.path;
    let mut out = Vec::new();
    let mut missing_fields = Vec::new();
    for field in &record_type.fields {
        if field.description.is_none() {
            missing_fields.push(field.key.as_str());
        }
        if let Some(raw) = field.description.as_deref() {
            if description_is_invalid_sentinel(raw) {
                out.push(finding(
                    "album_field_description_invalid",
                    AlbumIssueSeverity::Warning,
                    path,
                    description_line(line_by_path, &field.key, None),
                    Some(format!("record.fields.{}.description", field.key)),
                    format!(
                        "the description of field {:?} must be one line of plain text",
                        field.key
                    ),
                ));
            } else if raw.chars().count() > DESCRIPTION_LIMIT {
                out.push(finding(
                    "album_field_description_long",
                    AlbumIssueSeverity::Warning,
                    path,
                    description_line(line_by_path, &field.key, None),
                    Some(format!("record.fields.{}.description", field.key)),
                    format!(
                        "keep the description of field {:?} to one short sentence (at most {DESCRIPTION_LIMIT} characters; aim for {DESCRIPTION_AIM})",
                        field.key
                    ),
                ));
            }
        }
        let FieldKind::Choices(choices) = &field.kind else {
            continue;
        };
        let mut missing = Vec::new();
        for choice in choices {
            let key_path = format!(
                "record.fields.{}.values.{}.description",
                field.key, choice.value
            );
            let line =
                description_line(line_by_path, &field.key, Some(&choice.value));
            if let Some(raw) = choice.description.as_deref() {
                if description_is_invalid_sentinel(raw) {
                    out.push(finding(
                        "album_choice_description_invalid",
                        AlbumIssueSeverity::Warning,
                        path,
                        line,
                        Some(key_path),
                        format!(
                            "the description of {:?} must be one line of plain text",
                            choice.value
                        ),
                    ));
                    continue;
                }
                if raw.chars().count() > DESCRIPTION_LIMIT {
                    out.push(finding(
                        "album_choice_description_long",
                        AlbumIssueSeverity::Warning,
                        path,
                        line,
                        Some(key_path),
                        format!(
                            "keep the description of {:?} to one short sentence (at most {DESCRIPTION_LIMIT} characters; aim for {DESCRIPTION_AIM})",
                            choice.value
                        ),
                    ));
                }
                continue;
            }
            missing.push(choice.value.as_str());
        }
        if missing.is_empty() {
            continue;
        }
        let listed = missing.join(", ");
        let count = missing.len();
        let noun = if count == 1 { "choice" } else { "choices" };
        let each = if count == 1 { "" } else { " each" };
        out.push(finding(
            "album_choice_description_missing",
            AlbumIssueSeverity::Warning,
            path,
            description_values_line(line_by_path, &field.key),
            Some(format!("record.fields.{}.values", field.key)),
            format!(
                "field {:?} has {count} {noun} without a description ({listed}); add one sentence{each}: what qualifies, and how it differs from its neighbours",
                field.key
            ),
        ));
    }
    if !missing_fields.is_empty() {
        let first = missing_fields[0];
        let count = missing_fields.len();
        let noun = if count == 1 { "field" } else { "fields" };
        let verb = if count == 1 { "has" } else { "have" };
        out.push(finding(
            "album_field_description_missing",
            AlbumIssueSeverity::Warning,
            path,
            description_line(line_by_path, first, None),
            Some("record.fields".to_owned()),
            format!(
                "{count} {noun} {verb} no description ({}); add one sentence each: what belongs in the field and how to decide it",
                missing_fields.join(", ")
            ),
        ));
    }
    out
}

fn description_line(
    line_by_path: &HashMap<String, usize>,
    field_key: &str,
    choice_key: Option<&str>,
) -> Option<usize> {
    let mut paths = Vec::new();
    if let Some(choice) = choice_key {
        paths.push(format!(
            "record.fields.{field_key}.values.{choice}.description"
        ));
        paths.push(format!("record.fields.{field_key}.values.{choice}"));
    } else {
        paths.push(format!("record.fields.{field_key}.description"));
    }
    paths.push(format!("record.fields.{field_key}"));
    // Flow-style field lines are skipped by key_line_map; climb to the
    // enclosing mapping.
    paths.push("record.fields".to_owned());
    paths.push("record".to_owned());
    paths
        .iter()
        .find_map(|path| line_by_path.get(path).copied())
}

fn description_values_line(
    line_by_path: &HashMap<String, usize>,
    field_key: &str,
) -> Option<usize> {
    [
        format!("record.fields.{field_key}.values"),
        format!("record.fields.{field_key}"),
        "record.fields".to_owned(),
        "record".to_owned(),
    ]
    .iter()
    .find_map(|path| line_by_path.get(path).copied())
}

/// One `album_track_key_unsafe` warning per declared choice key of every
/// effective track field that is not path-safe (reserved characters, a
/// `.md` suffix, or an ASCII case-twin in the same field), plus one per
/// descendant of a path-unsafe choice. The track for that key is skipped.
fn track_key_findings(
    declaration: &AlbumDeclaration,
    line_by_path: &HashMap<String, usize>,
) -> Vec<AlbumFinding> {
    let fields =
        crate::native::albums::tracks::effective_track_fields(declaration);
    let mut out = Vec::new();
    for field in fields {
        let FieldKind::Choices(choices) = &field.kind else {
            continue;
        };
        for choice in choices {
            if crate::native::albums::tracks::track_key_is_effectively_safe(
                field,
                &choice.value,
            ) {
                continue;
            }
            // Name the unsafe ancestor when this key descends from one.
            let unsafe_ancestor =
                crate::native::albums::tracks::unsafe_outline_ancestor(
                    field,
                    &choice.value,
                );
            let message = match unsafe_ancestor {
                Some(ancestor) if ancestor != choice.value => format!(
                    "track key {:?} in field {:?} descends from path-unsafe {:?}; this track is skipped",
                    choice.value, field.key, ancestor
                ),
                _ => format!(
                    "track key {:?} in field {:?} is not path-safe; this track is skipped",
                    choice.value, field.key
                ),
            };
            out.push(finding(
                "album_track_key_unsafe",
                AlbumIssueSeverity::Warning,
                &declaration.path,
                line_by_path
                    .get(&format!(
                        "record.fields.{}.values.{}",
                        field.key, choice.value
                    ))
                    .copied()
                    .or_else(|| {
                        declaration.schema_field_lines.get(&field.key).copied()
                    }),
                Some(format!(
                    "record.fields.{}.values.{}",
                    field.key, choice.value
                )),
                message,
            ));
        }
    }
    out
}

fn valid_album_stem(stem: &str) -> bool {
    stem == stem.to_ascii_lowercase()
        && is_route_token(stem)
        && !RESERVED_ALBUM_STEMS.contains(&stem)
}

/// One vault-root album route: a capture token with no separators, dots, or
/// reserved folder names. The returned stem is lower-cased.
pub(crate) fn confined_album_route(route: &str) -> Option<String> {
    if route.is_empty() || Path::new(route).is_absolute() {
        return None;
    }
    if !is_route_token(route) {
        return None;
    }
    let stem = route.to_ascii_lowercase();
    (!RESERVED_ALBUM_STEMS.contains(&stem.as_str())).then_some(stem)
}

fn top_level_string(
    frontmatter: &Frontmatter<'_>,
    key: AlbumFrontmatterKey,
) -> Option<String> {
    let raw = frontmatter_top_level_value(frontmatter, key.as_str())?.trim();
    if raw.is_empty() {
        return None;
    }
    let value = trim_yaml_scalar(raw).trim();
    if value.is_empty()
        || (value.starts_with(['[', '{', '|', '>'])
            && !(key == AlbumFrontmatterKey::Parent && value.starts_with("[[")))
    {
        None
    } else {
        Some(strip_yaml_comment(value).to_owned())
    }
}

/// Decode the top-level `title` entry from its own span: the first column-0
/// `title:` line plus any indented or blank continuation lines up to the
/// next column-0 non-blank line, parsed as a one-key mapping. A malformed
/// neighbouring key (such as a broken `record:` block) therefore cannot hide
/// the title. Returns the decoded state and the key's physical 1-based line.
fn frontmatter_title(
    frontmatter: &Frontmatter<'_>,
) -> (FrontmatterTitle, Option<usize>) {
    let key = AlbumFrontmatterKey::Title.as_str();
    let Some(start) = frontmatter.lines.iter().position(|line| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'))
    }) else {
        return (FrontmatterTitle::Absent, None);
    };
    let mut end = start + 1;
    while end < frontmatter.lines.len() {
        let line = frontmatter.lines[end];
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            break;
        }
        end += 1;
    }
    let yaml = frontmatter.lines[start..end].join("\n");
    let value = match serde_yaml::from_str::<Value>(&yaml) {
        Ok(Value::Mapping(mapping)) => mapping_get(&mapping, key).cloned(),
        _ => None,
    };
    let state = match value {
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.contains(['\n', '\r']) {
                FrontmatterTitle::Invalid
            } else {
                FrontmatterTitle::Valid(trimmed.to_owned())
            }
        }
        _ => FrontmatterTitle::Invalid,
    };
    (state, Some(start + 2))
}

/// A top-level field-selector key (`walk_by`, `index_group_by`), decoded
/// from its own span only.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FrontmatterSelector {
    Absent,
    Valid(String),
    Invalid,
}

impl FrontmatterSelector {
    /// The authored field name, when the key decoded to a usable string.
    fn valid_name(&self) -> Option<String> {
        match self {
            Self::Valid(name) => Some(name.clone()),
            Self::Absent | Self::Invalid => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RawWalkBy {
    Absent,
    Disabled,
    Field(String),
    Invalid { is_true_bool: bool },
}

impl RawWalkBy {
    fn valid_name(&self) -> Option<String> {
        match self {
            Self::Field(name) => Some(name.clone()),
            Self::Absent | Self::Disabled | Self::Invalid { .. } => None,
        }
    }
}

/// Finding codes one selector key reports, named after its own key.
struct SelectorCodes {
    key: &'static str,
    unknown: &'static str,
    not_choices: &'static str,
    /// Whether an `area` or `root` field also qualifies.
    allow_notes: bool,
}

fn decode_top_level_yaml_entry(
    frontmatter: &Frontmatter<'_>,
    key: AlbumFrontmatterKey,
) -> Option<(Option<Value>, usize)> {
    let key = key.as_str();
    let start = frontmatter.lines.iter().position(|line| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'))
    })?;
    let mut end = start + 1;
    while end < frontmatter.lines.len() {
        let line = frontmatter.lines[end];
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            break;
        }
        end += 1;
    }
    let yaml = frontmatter.lines[start..end].join("\n");
    let value = match serde_yaml::from_str::<Value>(&yaml) {
        Ok(Value::Mapping(mapping)) => mapping_get(&mapping, key).cloned(),
        _ => None,
    };
    Some((value, start + 2))
}

fn frontmatter_walk_by(
    frontmatter: &Frontmatter<'_>,
) -> (RawWalkBy, Option<usize>) {
    let Some((value, line)) =
        decode_top_level_yaml_entry(frontmatter, AlbumFrontmatterKey::WalkBy)
    else {
        return (RawWalkBy::Absent, None);
    };
    let state = match value {
        Some(Value::Bool(false)) => RawWalkBy::Disabled,
        Some(Value::Bool(true)) => RawWalkBy::Invalid { is_true_bool: true },
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.contains(['\n', '\r']) {
                RawWalkBy::Invalid {
                    is_true_bool: false,
                }
            } else {
                RawWalkBy::Field(trimmed.to_owned())
            }
        }
        _ => RawWalkBy::Invalid {
            is_true_bool: false,
        },
    };
    (state, Some(line))
}

/// Decode the top-level `key` entry from its own span: the first column-0
/// `key:` line plus any indented or blank continuation lines up to the
/// next column-0 non-blank line, parsed as a one-key mapping. Quoted,
/// escaped, and commented spellings share one effective selection. Keep
/// this repair local to the selector keys (`walk_by`, `index_group_by`).
fn frontmatter_selector(
    frontmatter: &Frontmatter<'_>,
    key: AlbumFrontmatterKey,
) -> (FrontmatterSelector, Option<usize>) {
    let Some((value, line)) = decode_top_level_yaml_entry(frontmatter, key)
    else {
        return (FrontmatterSelector::Absent, None);
    };
    let state = match value {
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.contains(['\n', '\r']) {
                FrontmatterSelector::Invalid
            } else {
                FrontmatterSelector::Valid(trimmed.to_owned())
            }
        }
        _ => FrontmatterSelector::Invalid,
    };
    (state, Some(line))
}

/// The effective selection for one selector key: a declared single-value
/// choices (or area or root when `allow_notes` is set) field, else `None` plus a
/// warning. Without a parsed schema there is nothing to check against, so the
/// selection is `None` without a finding, exactly as `walk_by` always behaved.
fn effective_selector(
    raw: Option<&str>,
    record_type: Option<&RecordType>,
    codes: &SelectorCodes,
    path: &str,
    line_by_path: &HashMap<String, usize>,
    findings: &mut Vec<AlbumFinding>,
) -> Option<String> {
    let name = raw?;
    let record_type = record_type?;
    let line = line_by_path.get(codes.key).copied();
    match record_type.field(name) {
        None => {
            findings.push(finding(
                codes.unknown,
                AlbumIssueSeverity::Warning,
                path,
                line,
                Some(codes.key.to_owned()),
                format!("{} names undeclared field {name:?}", codes.key),
            ));
            None
        }
        Some(field) => match &field.kind {
            FieldKind::Choices(_) if !field.list => Some(name.to_owned()),
            FieldKind::Area | FieldKind::Root
                if codes.allow_notes && !field.list =>
            {
                Some(name.to_owned())
            }
            _ => {
                let kinds = if !codes.allow_notes {
                    "choices"
                } else if crate::native::records::area::has_any_area_field(
                    record_type,
                ) {
                    "choices or area"
                } else if grouping::root_field(&record_type.fields).is_some() {
                    "choices or root"
                } else {
                    "choices"
                };
                let message = format!(
                    "{} must name a single-value {kinds} field",
                    codes.key
                );
                findings.push(finding(
                    codes.not_choices,
                    AlbumIssueSeverity::Warning,
                    path,
                    line,
                    Some(codes.key.to_owned()),
                    message,
                ));
                None
            }
        },
    }
}

fn decode_summary(frontmatter: &Frontmatter<'_>) -> Option<String> {
    let key = AlbumFrontmatterKey::Summary.as_str();
    let index = frontmatter.lines.iter().position(|line| {
        !line.starts_with([' ', '\t'])
            && line
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(':'))
    })?;
    let raw = frontmatter.lines[index]
        .strip_prefix(key)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or("")
        .trim();
    if raw.starts_with(['|', '>']) {
        let mut lines = Vec::new();
        for line in &frontmatter.lines[index + 1..] {
            if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
                break;
            }
            lines.push(line.trim());
        }
        let value = lines.join("\n");
        return Some(value.trim().to_owned());
    }
    if raw.is_empty() {
        return Some(String::new());
    }
    if let Ok(Value::String(value)) = serde_yaml::from_str::<Value>(raw) {
        return Some(value);
    }
    Some(strip_yaml_comment(trim_yaml_scalar(raw)).to_owned())
}

fn strip_yaml_comment(raw: &str) -> &str {
    raw.find(" #").map_or(raw, |index| &raw[..index]).trim_end()
}

fn summary_findings(
    summary: Option<&str>,
    frontmatter: &Frontmatter<'_>,
) -> Vec<(&'static str, String, Option<usize>)> {
    let key = AlbumFrontmatterKey::Summary.as_str();
    let line = frontmatter
        .lines
        .iter()
        .position(|entry| {
            !entry.starts_with([' ', '\t'])
                && entry
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with(':'))
        })
        .map(|index| index + 2);
    let Some(summary) = summary.filter(|summary| !summary.trim().is_empty())
    else {
        return vec![(
            "album_summary_missing",
            "add a one-line `summary:` describing this album".to_owned(),
            line,
        )];
    };
    let mut findings = Vec::new();
    if summary.contains('\n') {
        findings.push((
            "album_summary_multiline",
            "keep `summary:` to one line".to_owned(),
            line,
        ));
    }
    let first_line = summary.lines().next().unwrap_or(summary);
    if first_line.chars().count() > SUMMARY_LIMIT {
        findings.push((
            "album_summary_long",
            "keep `summary:` to at most 140 characters".to_owned(),
            line,
        ));
    }
    findings
}

fn parse_top_level_list(
    frontmatter: &Frontmatter<'_>,
    key: AlbumFrontmatterKey,
) -> Result<Option<Vec<String>>, String> {
    let key = key.as_str();
    let Some(index) = frontmatter.lines.iter().position(|line| {
        !line.starts_with([' ', '\t'])
            && line
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(':'))
    }) else {
        return Ok(None);
    };
    let raw = frontmatter.lines[index]
        .strip_prefix(key)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or("")
        .trim();
    if raw.starts_with('[') {
        let Ok(Value::Sequence(items)) = serde_yaml::from_str::<Value>(raw)
        else {
            return Err("index_facets must be an ordered list of field names"
                .to_owned());
        };
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            let Some(value) = item.as_str() else {
                return Err(
                    "index_facets entries must be non-empty strings".to_owned()
                );
            };
            if value.trim().is_empty() {
                return Err(
                    "index_facets entries must be non-empty strings".to_owned()
                );
            }
            values.push(value.to_owned());
        }
        return Ok(Some(values));
    }
    if !raw.is_empty() {
        return Err(
            "index_facets must be an ordered list of field names".to_owned()
        );
    }
    let mut values = Vec::new();
    for line in &frontmatter.lines[index + 1..] {
        if !line.starts_with([' ', '\t']) && !line.trim().is_empty() {
            break;
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some(item) = line.trim().strip_prefix('-') else {
            return Err(
                "index_facets must use a YAML list of field names".to_owned()
            );
        };
        let item = item.trim();
        if let Some(value) =
            item.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        {
            values.push(value.to_owned());
        } else if let Some(value) =
            item.strip_prefix('\'').and_then(|s| s.strip_suffix('\''))
        {
            values.push(value.to_owned());
        } else if !item.is_empty() {
            let value = strip_yaml_comment(item).trim();
            if value.is_empty() {
                return Err(
                    "index_facets entries must be non-empty strings".to_owned()
                );
            }
            values.push(value.to_owned());
        } else {
            return Err(
                "index_facets entries must be non-empty strings".to_owned()
            );
        }
    }
    Ok(Some(values))
}

/// One top-level key's own YAML, with the 1-based line where it starts.
struct KeySection {
    yaml: String,
    line_number: usize,
}

fn key_section(
    frontmatter: &Frontmatter<'_>,
    key: AlbumFrontmatterKey,
) -> Option<KeySection> {
    let key = key.as_str();
    let start = frontmatter.lines.iter().position(|line| {
        !line.starts_with([' ', '\t'])
            && line
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(':'))
    })?;
    let mut end = start + 1;
    while end < frontmatter.lines.len() {
        let line = frontmatter.lines[end];
        if !line.starts_with([' ', '\t'])
            && !line.trim().is_empty()
            && !line.trim_start().starts_with('#')
        {
            break;
        }
        end += 1;
    }
    Some(KeySection {
        yaml: frontmatter.lines[start..end].join("\n"),
        line_number: start + 2,
    })
}

/// Indentation-aware YAML key → 1-based physical line map for nested
/// frontmatter diagnostics. Bank reuses this walk for `bank:` key paths.
pub(crate) fn key_line_map(
    frontmatter: &Frontmatter<'_>,
) -> HashMap<String, usize> {
    let mut lines_by_path = HashMap::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    for (index, line) in frontmatter.lines.iter().enumerate() {
        let indentation = line.bytes().take_while(|byte| *byte == b' ').count();
        let trimmed = line.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with(['#', '-'])
            || line.contains(['{', '}'])
        {
            continue;
        }
        let Some((raw_key, after_colon)) = trimmed.split_once(':') else {
            continue;
        };
        if !after_colon.is_empty() && !after_colon.starts_with([' ', '\t', '#'])
        {
            continue;
        }
        let key = raw_key.trim().trim_matches(['\'', '"']);
        if key.is_empty() {
            continue;
        }
        while stack
            .last()
            .is_some_and(|(indent, _)| *indent >= indentation)
        {
            stack.pop();
        }
        let mut path = stack
            .iter()
            .map(|(_, key)| key.as_str())
            .collect::<Vec<_>>();
        path.push(key);
        lines_by_path.insert(path.join("."), index + 2);
        stack.push((indentation, key.to_owned()));
    }
    lines_by_path
}

fn recover_noun_from_yaml(yaml: &str) -> Option<String> {
    let record = yaml.strip_prefix("record:")?.trim_start();
    if record.starts_with('{') {
        return recover_noun_from_flow(record);
    }
    recover_noun_from_block(yaml)
}

fn recover_noun_from_flow(record: &str) -> Option<String> {
    let inner = record.strip_prefix('{')?;
    let inner = inner.strip_suffix('}').unwrap_or(inner);
    for item in split_flow_items(inner) {
        let Some((key, value)) = item.split_once(':') else {
            continue;
        };
        if yaml_key_name(key) == "noun" {
            return recover_yaml_scalar(value);
        }
    }
    None
}

fn recover_noun_from_block(yaml: &str) -> Option<String> {
    let mut child_indent = None;
    for line in yaml.lines().skip(1) {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        if child_indent.is_none() {
            child_indent = Some(indent);
        }
        if Some(indent) != child_indent {
            continue;
        }
        let trimmed = line.trim_start();
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        if !value.is_empty() && !value.starts_with([' ', '\t', '#']) {
            continue;
        }
        if yaml_key_name(key) == "noun" {
            return recover_yaml_scalar(value);
        }
    }
    None
}

fn yaml_key_name(raw: &str) -> String {
    trim_yaml_scalar(raw.trim()).trim().to_owned()
}

fn recover_yaml_scalar(raw: &str) -> Option<String> {
    let stripped = strip_yaml_comment(raw).trim();
    if stripped.is_empty() {
        return None;
    }
    let value = trim_yaml_scalar(stripped).trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn split_flow_items(raw: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(active_quote) = quote {
            if character == active_quote {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                items.push(raw[start..index].trim());
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    if start <= raw.len() {
        items.push(raw[start..].trim());
    }
    items
}

fn mapping_get<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a Value> {
    mapping.get(Value::String(key.to_owned()))
}

fn schema_finding(path: &str, diagnostic: &RecordDiagnostic) -> AlbumFinding {
    schema_issue(AlbumIssueSeverity::Error, path, diagnostic)
}

fn schema_warning(path: &str, diagnostic: &RecordDiagnostic) -> AlbumFinding {
    schema_issue(AlbumIssueSeverity::Warning, path, diagnostic)
}

fn schema_issue(
    severity: AlbumIssueSeverity,
    path: &str,
    diagnostic: &RecordDiagnostic,
) -> AlbumFinding {
    AlbumFinding {
        code: diagnostic.album_issue_code(),
        severity,
        path: path.to_owned(),
        line_number: diagnostic.line_number,
        key_path: diagnostic.key_path.clone(),
        message: diagnostic.message.clone(),
        suggestions: diagnostic.suggestions.clone(),
    }
}

fn finding(
    code: &'static str,
    severity: AlbumIssueSeverity,
    path: &str,
    line_number: Option<usize>,
    key_path: Option<String>,
    message: impl Into<String>,
) -> AlbumFinding {
    AlbumFinding {
        code,
        severity,
        path: path.to_owned(),
        line_number,
        key_path,
        message: message.into(),
        suggestions: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{parse_album_declaration, AlbumIssueSeverity};

    fn parse(text: &str) -> super::AlbumDeclaration {
        parse_album_declaration(Path::new("eat.md"), text)
            .expect("album declaration")
    }

    fn non_description_findings(
        declaration: &super::AlbumDeclaration,
    ) -> Vec<&super::AlbumFinding> {
        declaration
            .findings
            .iter()
            .filter(|finding| !finding.code.contains("description"))
            .collect()
    }

    #[test]
    fn album_type_spellings_match_existing_frontmatter_grammar() {
        for type_line in [
            "type: \"[[album]]\"",
            "type: [[album]]",
            "type: [\"[[area]]\", \"[[album]]\"]",
            "type:\n  - \"[[area]]\"\n  - \"[[album]]\"",
        ] {
            let text = format!(
                "---\n{type_line}\nrecord: {{noun: restaurant}}\n---\n# Eat\n"
            );
            assert!(
                parse_album_declaration(Path::new("eat.md"), &text).is_some()
            );
        }
    }

    #[test]
    fn block_and_flow_schema_preserve_field_and_choice_order() {
        let block = parse(
            "---\ntype: [[album]]\nparent: [[body]]\nsummary: Food\nrecord:\n  noun: restaurant\n  fields:\n    status:\n      values:\n        to_try: 🔖 To try\n        liked: 💚 Liked\n    location: {}\n---\n# Eat\n",
        );
        assert_eq!(block.noun_claim.as_deref(), Some("restaurant"));
        assert_eq!(
            block
                .record_type
                .as_ref()
                .unwrap()
                .fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            ["status", "location"]
        );
        assert_eq!(
            match &block.record_type.as_ref().unwrap().fields[0].kind {
                crate::native::records::schema::FieldKind::Choices(choices) => {
                    choices
                        .iter()
                        .map(|choice| choice.value.as_str())
                        .collect::<Vec<_>>()
                }
                _ => panic!("ordered choices"),
            },
            ["to_try", "liked"]
        );

        let flow = parse(
            "---\ntype: [[album]]\nrecord: {noun: movie, fields: {year: {values: number, min: 1900}}}\n---\n# Movies\n",
        );
        assert!(flow.record_type.is_some());
        assert!(flow.schema_diagnostic.is_none());
    }

    #[test]
    fn optional_fields_and_display_defaults_include_acronym_plural_rule() {
        let restaurant = parse(
            "---\ntype: [[album]]\nrecord: {noun: restaurant}\n---\n# Eat\n",
        );
        assert_eq!(restaurant.label.as_deref(), Some("Restaurant"));
        assert_eq!(restaurant.plural.as_deref(), Some("restaurants"));
        assert!(restaurant.record_type.as_ref().unwrap().fields.is_empty());

        let tv = parse(
            "---\ntype: [[album]]\nrecord: {noun: tv_show, label: 'TV show'}\n---\n# TV\n",
        );
        assert_eq!(tv.plural.as_deref(), Some("TV shows"));
    }

    #[test]
    fn invalid_field_options_have_physical_line_and_full_key_path() {
        let declaration = parse(
            "---\r\ntype: [[album]]\r\nsummary: Restaurants\r\nrecord:\r\n  noun: restaurant\r\n  fields:\r\n    location:\r\n      requred: true\r\n---\r\n",
        );
        let diagnostic = declaration.schema_diagnostic.as_ref().unwrap();
        assert_eq!(diagnostic.file_path.as_deref(), Some(Path::new("eat.md")));
        assert_eq!(diagnostic.line_number, Some(8));
        assert_eq!(
            diagnostic.key_path.as_deref(),
            Some("record.fields.location.requred")
        );
        assert_eq!(diagnostic.suggestions, ["required"]);
        assert_eq!(
            declaration
                .findings
                .iter()
                .find(|finding| finding.code == "album_schema_invalid")
                .unwrap()
                .severity,
            AlbumIssueSeverity::Error
        );
    }

    #[test]
    fn nested_repeated_key_lines_follow_the_full_path() {
        let declaration = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: restaurant\n  fields:\n    values:\n      values: []\n---\n",
        );
        let diagnostic = declaration.schema_diagnostic.as_ref().unwrap();
        assert_eq!(
            diagnostic.key_path.as_deref(),
            Some("record.fields.values.values")
        );
        assert_eq!(diagnostic.line_number, Some(7));
    }

    #[test]
    fn invalid_schema_keeps_the_noun_claim() {
        let declaration = parse(
            "---\ntype: [[album]]\nrecord: {noun: restaurant, fields: {title: {}}}\n---\n",
        );
        assert_eq!(declaration.noun_claim.as_deref(), Some("restaurant"));
        assert!(declaration.record_type.is_none());
    }

    #[test]
    fn all_existing_field_kinds_defaults_bounds_and_lists_are_reused() {
        let declaration = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: sample\n  fields:\n    name: {required: true, default: Example}\n    status: {values: {ready: Ready, later: Later}}\n    visited: {values: date, default: today}\n    related: {values: link, list: true}\n    url: {values: url}\n    score: {values: number, min: 0, max: 5, default: 3}\n    region: {values: area}\n---\n",
        );
        let record_type = declaration.record_type.as_ref().unwrap();
        assert!(matches!(
            &record_type.field("name").unwrap().kind,
            super::super::records::schema::FieldKind::Text
        ));
        assert!(matches!(
            &record_type.field("status").unwrap().kind,
            super::super::records::schema::FieldKind::Choices(_)
        ));
        assert!(matches!(
            &record_type.field("visited").unwrap().kind,
            super::super::records::schema::FieldKind::Date
        ));
        assert!(matches!(
            &record_type.field("related").unwrap().kind,
            super::super::records::schema::FieldKind::Link
        ));
        assert!(matches!(
            &record_type.field("url").unwrap().kind,
            super::super::records::schema::FieldKind::Url
        ));
        assert!(matches!(
            &record_type.field("score").unwrap().kind,
            super::super::records::schema::FieldKind::Number
        ));
        assert!(matches!(
            &record_type.field("region").unwrap().kind,
            super::super::records::schema::FieldKind::Area
        ));
        assert!(record_type.field("related").unwrap().list);
        assert!(record_type.field("score").unwrap().default.is_some());
    }

    #[test]
    fn album_nouns_stems_and_index_metadata_are_validated() {
        let reserved =
            parse("---\ntype: [[album]]\nrecord: {noun: album}\n---\n");
        assert_eq!(reserved.noun_claim.as_deref(), Some("album"));
        assert!(reserved.schema_diagnostic.is_some());

        let invalid_stem = parse_album_declaration(
            Path::new("Bad Stem.md"),
            "---\ntype: [[album]]\nrecord: {noun: sample}\n---\n",
        )
        .unwrap();
        assert!(invalid_stem
            .findings
            .iter()
            .any(|finding| finding.code == "album_stem_invalid"));

        let metadata = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nsummary: Sample collection\nindex_by: status\nindex_facets:\n  - location\n  - status\nrecord:\n  noun: sample\n  fields:\n    status: {values: {ready: Ready}}\n    location: {}\n---\n",
        )
        .unwrap();
        assert_eq!(metadata.index_by.as_deref(), Some("status"));
        assert_eq!(metadata.index_facets, ["location", "status"]);
        assert!(
            non_description_findings(&metadata).is_empty(),
            "{:?}",
            metadata.findings
        );

        let bad_index = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nindex_by: missing\nrecord: {noun: sample, fields: {status: {}}}\n---\n",
        )
        .unwrap();
        assert!(bad_index
            .findings
            .iter()
            .any(|finding| finding.code == "album_index_field_unknown"));
    }

    #[test]
    fn walk_by_validates_a_single_value_choices_field() {
        let valid = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nsummary: Sample\nwalk_by: section\nindex_by: status\nrecord:\n  noun: sample\n  fields:\n    status: {values: {open: Open}}\n    section: {values: {intro: Intro, body: Body}}\n---\n",
        )
        .unwrap();
        assert_eq!(valid.walk_by.as_deref(), Some("section"));
        assert!(valid.walk_by_authored);
        assert_eq!(valid.index_by.as_deref(), Some("status"));
        assert!(
            non_description_findings(&valid).is_empty(),
            "{:?}",
            valid.findings
        );

        let unknown = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nwalk_by: missing\nrecord: {noun: sample, fields: {status: {values: {open: Open}}}}\n---\n",
        )
        .unwrap();
        assert_eq!(unknown.walk_by, None);
        assert!(unknown.walk_by_authored);
        let finding = unknown
            .findings
            .iter()
            .find(|finding| finding.code == "album_walk_field_unknown")
            .expect("unknown walk_by finding");
        assert_eq!(finding.severity, AlbumIssueSeverity::Warning);
        assert_eq!(finding.key_path.as_deref(), Some("walk_by"));
        assert_eq!(finding.line_number, Some(3));
        assert_eq!(
            finding.message,
            "walk_by names undeclared field \"missing\""
        );

        let text_field = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nwalk_by: location\nrecord: {noun: sample, fields: {location: {}, status: {values: {open: Open}}}}\n---\n",
        )
        .unwrap();
        assert_eq!(text_field.walk_by, None);
        assert!(text_field.findings.iter().any(|finding| {
            finding.code == "album_walk_by_not_choices"
                && finding.message
                    == "walk_by must name a single-value choices field"
        }));

        let list_field = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nwalk_by: tags\nrecord: {noun: sample, fields: {tags: {list: true, values: {a: A}}}}\n---\n",
        )
        .unwrap();
        assert_eq!(list_field.walk_by, None);
        assert!(list_field
            .findings
            .iter()
            .any(|finding| finding.code == "album_walk_by_not_choices"));

        let malformed = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nwalk_by: \"  \"\nrecord: {noun: sample, fields: {status: {values: {open: Open}}}}\n---\n",
        )
        .unwrap();
        assert_eq!(malformed.walk_by, None);
        let finding = malformed
            .findings
            .iter()
            .find(|finding| finding.code == "album_walk_by_invalid")
            .expect("malformed walk_by finding");
        assert_eq!(finding.severity, AlbumIssueSeverity::Warning);
        assert_eq!(finding.key_path.as_deref(), Some("walk_by"));
        assert_eq!(finding.message, "walk_by must be a non-empty field name");
        assert!(malformed.walk_by_authored);

        let absent = parse_album_declaration(
            Path::new("sample.md"),
            "---\ntype: [[album]]\nrecord: {noun: sample, fields: {status: {values: {open: Open}}}}\n---\n",
        )
        .unwrap();
        assert_eq!(absent.walk_by, None);
        assert!(!absent.walk_by_authored);
    }

    #[test]
    fn walk_by_quoted_commented_and_escaped_share_effective_selection() {
        let schema = "summary: Sample\nrecord:\n  noun: sample\n  fields:\n    status: {values: {open: Open}}\n    section: {values: {intro: Intro}}\n";
        for line in [
            "walk_by: status",
            "walk_by: \"status\"",
            "walk_by: 'status'",
            "walk_by: \"status\" # authored",
            "walk_by: status # authored",
        ] {
            let declaration = parse_album_declaration(
                Path::new("sample.md"),
                &format!("---\ntype: [[album]]\n{line}\n{schema}---\n"),
            )
            .unwrap();
            assert_eq!(
                declaration.walk_by.as_deref(),
                Some("status"),
                "line {line:?}"
            );
            assert!(declaration.walk_by_authored, "line {line:?}");
            assert!(
                !declaration
                    .findings
                    .iter()
                    .any(|finding| finding.code.starts_with("album_walk")),
                "line {line:?}: {:?}",
                declaration.findings
            );
        }
    }

    #[test]
    fn index_group_by_validates_a_single_value_choices_field() {
        let valid = parse(
            "---\ntype: [[album]]\nsummary: Sample\nindex_group_by: section\nindex_by: status\nrecord:\n  noun: sample\n  fields:\n    status: {values: {open: Open}}\n    section: {values: {intro: Intro, body: Body}}\n---\n",
        );
        assert_eq!(valid.index_group_by.as_deref(), Some("section"));
        // It is independent of the walk selector.
        assert_eq!(valid.walk_by, None);
        assert!(!valid.walk_by_authored);
        assert_eq!(valid.index_by.as_deref(), Some("status"));
        assert!(
            non_description_findings(&valid).is_empty(),
            "{:?}",
            valid.findings
        );

        let absent = parse(
            "---\ntype: [[album]]\nrecord: {noun: sample, fields: {status: {values: {open: Open}}}}\n---\n",
        );
        assert_eq!(absent.index_group_by, None);
        assert!(!absent
            .findings
            .iter()
            .any(|finding| finding.code.starts_with("album_index_group")));
    }

    #[test]
    fn index_group_by_quoted_and_commented_share_effective_selection() {
        let schema = "summary: Sample\nrecord:\n  noun: sample\n  fields:\n    status: {values: {open: Open}}\n    section: {values: {intro: Intro}}\n";
        for line in [
            "index_group_by: section",
            "index_group_by: \"section\"",
            "index_group_by: 'section'",
            "index_group_by: \"section\" # authored",
            "index_group_by: section # authored",
            "index_group_by: \"sec\\x74ion\"",
        ] {
            let declaration = parse_album_declaration(
                Path::new("sample.md"),
                &format!("---\ntype: [[album]]\n{line}\n{schema}---\n"),
            )
            .unwrap();
            assert_eq!(
                declaration.index_group_by.as_deref(),
                Some("section"),
                "line {line:?}"
            );
            assert!(
                !declaration.findings.iter().any(|finding| finding
                    .code
                    .starts_with("album_index_group")),
                "line {line:?}: {:?}",
                declaration.findings
            );
        }
    }

    #[test]
    fn invalid_index_group_by_warns_falls_back_and_never_errors() {
        let fields = "record:\n  noun: sample\n  fields:\n    status: {values: {open: Open}}\n    location: {}\n    tags: {list: true, values: {a: A}}\n";
        for (key, code, message) in [
            (
                "index_group_by: \"  \"\n",
                "album_index_group_by_invalid",
                "index_group_by must be a non-empty field name",
            ),
            (
                "index_group_by: |\n  one\n  two\n",
                "album_index_group_by_invalid",
                "index_group_by must be a non-empty field name",
            ),
            (
                "index_group_by: [status]\n",
                "album_index_group_by_invalid",
                "index_group_by must be a non-empty field name",
            ),
            (
                "index_group_by: missing\n",
                "album_index_group_field_unknown",
                "index_group_by names undeclared field \"missing\"",
            ),
            (
                "index_group_by: location\n",
                "album_index_group_by_not_choices",
                "index_group_by must name a single-value choices field",
            ),
            (
                "index_group_by: tags\n",
                "album_index_group_by_not_choices",
                "index_group_by must name a single-value choices field",
            ),
        ] {
            let declaration = parse(&format!(
                "---\ntype: [[album]]\nsummary: Sample\n{key}{fields}---\n"
            ));
            assert_eq!(declaration.index_group_by, None, "key {key:?}");
            let finding = declaration
                .findings
                .iter()
                .find(|finding| finding.code == code)
                .unwrap_or_else(|| {
                    panic!("key {key:?}: {:?}", declaration.findings)
                });
            assert_eq!(finding.severity, AlbumIssueSeverity::Warning);
            assert_eq!(finding.key_path.as_deref(), Some("index_group_by"));
            assert_eq!(finding.message, message, "key {key:?}");
            assert!(
                !declaration.findings.iter().any(
                    |finding| finding.severity == AlbumIssueSeverity::Error
                ),
                "key {key:?}: {:?}",
                declaration.findings
            );
            // The walk selector is untouched by a bad heading key.
            assert!(!declaration.walk_by_authored);
        }
    }

    #[test]
    fn malformed_flow_yaml_retains_a_recoverable_noun_claim() {
        let declaration = parse(
            "---\ntype: [[album]]\nrecord: {noun: restaurant, fields: {status: [}\n---\n",
        );
        assert_eq!(declaration.noun_claim.as_deref(), Some("restaurant"));
        let diagnostic = declaration.schema_diagnostic.as_ref().unwrap();
        assert_eq!(diagnostic.file_path.as_deref(), Some(Path::new("eat.md")));
        assert!(diagnostic.line_number.is_some());
        assert_eq!(diagnostic.key_path.as_deref(), Some("record"));
    }

    #[test]
    fn noun_recovery_keeps_only_a_direct_record_noun() {
        let commented = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: restaurant # comment\n  fields: [\n---\n",
        );
        assert_eq!(commented.noun_claim.as_deref(), Some("restaurant"));
        assert!(commented.record_type.is_none());

        let quoted = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: \"restaurant\"\n  fields: [\n---\n",
        );
        assert_eq!(quoted.noun_claim.as_deref(), Some("restaurant"));

        let unclosed_flow = parse(
            "---\ntype: [[album]]\nrecord: {noun: restaurant, fields: [\n---\n",
        );
        assert_eq!(unclosed_flow.noun_claim.as_deref(), Some("restaurant"));

        let nested_only = parse(
            "---\ntype: [[album]]\nrecord:\n  fields:\n    thing:\n      noun: restaurant\n    broken: [\n---\n",
        );
        assert_eq!(nested_only.noun_claim, None);
        assert_eq!(nested_only.stem, "eat");
    }

    #[test]
    fn top_level_album_facts_do_not_read_nested_record_fields() {
        let declaration = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: sample\n  label: Nested\n  fields:\n    summary: {}\n---\n# First H1\n",
        );
        assert_eq!(declaration.title, "First H1");
        assert_eq!(declaration.label.as_deref(), Some("Nested"));
        assert_eq!(declaration.summary, None);
        assert!(declaration
            .findings
            .iter()
            .any(|finding| finding.code == "album_summary_missing"));
    }

    fn title_findings(
        declaration: &super::AlbumDeclaration,
    ) -> Vec<&super::AlbumFinding> {
        declaration
            .findings
            .iter()
            .filter(|finding| finding.code == "album_title_invalid")
            .collect()
    }

    #[test]
    fn frontmatter_title_beats_h1_alias_and_stem() {
        let declaration = parse(
            "---\ntype: [[album]]\ntitle: Restaurants\naliases: [Food]\nsummary: Food\nrecord: {noun: restaurant}\n---\n\n# Eat Here\n",
        );
        assert_eq!(declaration.title, "Restaurants");
        assert_eq!(
            declaration.title_key,
            super::FrontmatterTitle::Valid("Restaurants".to_owned())
        );
        assert!(title_findings(&declaration).is_empty());

        let quoted = parse(
            "---\ntype: [[album]]\ntitle: \"  Ma \\\"Pa\\\" Deli  \"\nsummary: Food\nrecord: {noun: restaurant}\n---\n",
        );
        assert_eq!(quoted.title, "Ma \"Pa\" Deli");
    }

    #[test]
    fn unusable_frontmatter_titles_fall_back_and_warn_with_their_line() {
        for title in [
            "title: \"  \"",
            "title: 42",
            "title: [a]",
            "title: |\n  first\n  second",
            "title:",
            "title: \"unclosed",
        ] {
            let declaration = parse(&format!(
                "---\ntype: [[album]]\nsummary: Food\n{title}\nrecord: {{noun: restaurant}}\n---\n\n# Eat Here\n"
            ));
            assert_eq!(declaration.title, "Eat Here", "{title}");
            assert_eq!(
                declaration.title_key,
                super::FrontmatterTitle::Invalid,
                "{title}"
            );
            let findings = title_findings(&declaration);
            assert_eq!(findings.len(), 1, "{title}");
            assert_eq!(findings[0].severity, AlbumIssueSeverity::Warning);
            assert_eq!(findings[0].line_number, Some(4), "{title}");
            assert_eq!(findings[0].key_path.as_deref(), Some("title"));
            assert_eq!(
                findings[0].message,
                "frontmatter title must be one nonblank line; using the H1, alias, or stem title"
            );
        }
    }

    #[test]
    fn absent_title_keeps_the_h1_alias_and_stem_chain() {
        let h1 = parse(
            "---\ntype: [[album]]\naliases: [Food]\nrecord: {noun: restaurant}\n---\n\n# Eat Here\n",
        );
        assert_eq!(h1.title, "Eat Here");
        assert_eq!(h1.title_key, super::FrontmatterTitle::Absent);
        let alias = parse(
            "---\ntype: [[album]]\naliases: [Food]\nrecord: {noun: restaurant}\n---\n\nIntro.\n",
        );
        assert_eq!(alias.title, "Food");
        let stem = parse_album_declaration(
            Path::new("tv_shows.md"),
            "---\ntype: [[album]]\nrecord: {noun: show}\n---\n",
        )
        .unwrap();
        assert_eq!(stem.title, "tv shows");
        for declaration in [&h1, &alias, &stem] {
            assert!(title_findings(declaration).is_empty());
        }
    }

    #[test]
    fn malformed_record_section_does_not_hide_a_valid_title() {
        let declaration = parse(
            "---\ntype: [[album]]\ntitle: Restaurants\nrecord: {noun: restaurant, fields: {status: [}\n---\n\n# Eat\n",
        );
        assert!(declaration.schema_diagnostic.is_some());
        assert_eq!(declaration.title, "Restaurants");
        assert!(title_findings(&declaration).is_empty());
    }

    fn tracks_album(extra: &str) -> super::AlbumDeclaration {
        let text = format!(
            "---\ntype: [[album]]\n{extra}record:\n  noun: spot\n  fields:\n    status:\n      values:\n        to_try: To try\n        liked: Liked\n    slot: {{list: true, values: {{morning: Morning}}}}\n    note: {{}}\n---\n"
        );
        parse_album_declaration(Path::new("eat.md"), &text)
            .expect("album declaration")
    }

    fn tracks_findings<'a>(
        declaration: &'a super::AlbumDeclaration,
        code: &str,
    ) -> Vec<&'a super::AlbumFinding> {
        declaration
            .findings
            .iter()
            .filter(|finding| finding.code == code)
            .collect()
    }

    #[test]
    fn tracks_key_absent_or_true_tracks_everything_unset_keeps_fingerprint() {
        use super::TrackSelection;
        use crate::native::albums::report::schema_fingerprint;

        let absent = tracks_album("");
        assert_eq!(absent.tracks, TrackSelection::Default);
        assert!(!absent.tracks_authored);
        assert!(tracks_findings(&absent, "album_tracks_invalid").is_empty());

        let explicit = tracks_album("tracks: true\n");
        assert_eq!(explicit.tracks, TrackSelection::Default);
        assert!(explicit.tracks_authored);
        assert!(tracks_findings(&explicit, "album_tracks_invalid").is_empty());

        let record_type = absent.record_type.as_ref().unwrap();
        let plural = absent.plural.as_deref();
        let base = schema_fingerprint(
            record_type,
            plural,
            &absent.walk_by_selection(),
            &TrackSelection::Default,
            None,
        );
        let authored = schema_fingerprint(
            record_type,
            plural,
            &explicit.walk_by_selection(),
            &explicit.tracks,
            None,
        );
        assert_eq!(base, authored);
    }

    #[test]
    fn tracks_lists_and_scalars_share_one_selection() {
        let block = tracks_album("tracks:\n  - slot\n  - status\n");
        assert_eq!(
            block.tracks,
            super::TrackSelection::Listed(vec![
                "slot".to_owned(),
                "status".to_owned()
            ])
        );
        assert!(block.tracks_authored);

        for line in [
            "tracks: [slot, status]",
            "tracks: [\"slot\", 'status']",
            "tracks: [slot] # just mornings",
        ] {
            let listed = tracks_album(&format!("{line}\n"));
            assert!(listed.tracks_authored, "{line}");
            assert!(
                tracks_findings(&listed, "album_tracks_invalid").is_empty(),
                "{line}: {:?}",
                listed.findings
            );
        }
    }

    #[test]
    fn tracks_invalid_shapes_hold_with_line_and_key_path() {
        use super::TrackSelection;

        for (extra, line) in [
            ("tracks: false\n", 3),
            ("tracks: status\n", 3),
            ("tracks: 42\n", 3),
            ("tracks:\n", 3),
        ] {
            let declaration = tracks_album(extra);
            if extra == "tracks: false\n" {
                assert_eq!(declaration.tracks, TrackSelection::Off);
                assert!(tracks_findings(&declaration, "album_tracks_invalid")
                    .is_empty());
                continue;
            }
            assert_eq!(declaration.tracks, TrackSelection::Invalid, "{extra}");
            assert!(declaration.tracks_authored, "{extra}");
            let findings =
                tracks_findings(&declaration, "album_tracks_invalid");
            assert_eq!(findings.len(), 1, "{extra}");
            assert_eq!(findings[0].severity, AlbumIssueSeverity::Warning);
            assert_eq!(findings[0].line_number, Some(line), "{extra}");
            assert_eq!(
                findings[0].key_path.as_deref(),
                Some("tracks"),
                "{extra}"
            );
        }
    }

    #[test]
    fn tracks_fingerprint_changes_only_on_effective_selection() {
        use super::TrackSelection;
        use crate::native::albums::report::schema_fingerprint;

        let baseline = tracks_album("");
        let record_type = baseline.record_type.as_ref().unwrap();
        let plural = baseline.plural.as_deref();
        let fingerprint = |tracks: &TrackSelection| {
            schema_fingerprint(
                record_type,
                plural,
                &super::WalkBySelection::Absent,
                tracks,
                None,
            )
        };

        let off = tracks_album("tracks: false\n");
        let invalid = tracks_album("tracks: 42\n");
        let listed = tracks_album("tracks: [status]\n");
        let reordered = tracks_album("tracks: [slot, status]\n");
        let single = tracks_album("tracks: [status, slot]\n");

        assert_ne!(fingerprint(&off.tracks), fingerprint(&baseline.tracks));
        assert_ne!(fingerprint(&invalid.tracks), fingerprint(&baseline.tracks));
        assert_ne!(fingerprint(&off.tracks), fingerprint(&invalid.tracks));
        assert_ne!(fingerprint(&listed.tracks), fingerprint(&baseline.tracks));
        // Authored order never affects the hash: both lists select the same
        // schema-ordered fields.
        assert_eq!(fingerprint(&reordered.tracks), fingerprint(&single.tracks));
    }

    #[test]
    fn unsafe_track_keys_warn_and_hold_their_tracks() {
        let declaration = parse_album_declaration(
            Path::new("eat.md"),
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status:\n      values:\n        liked: Liked\n        a/b: Slash\n---\n",
        )
        .unwrap();
        let findings = tracks_findings(&declaration, "album_track_key_unsafe");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, AlbumIssueSeverity::Warning);
        assert_eq!(
            findings[0].key_path.as_deref(),
            Some("record.fields.status.values.a/b")
        );
        assert!(findings[0].line_number.is_some());
    }

    #[test]
    fn track_noun_is_reserved_for_builtin_note_types() {
        let declaration =
            parse("---\ntype: [[album]]\nrecord: {noun: track}\n---\n");
        assert_eq!(declaration.noun_claim.as_deref(), Some("track"));
        assert!(declaration.schema_diagnostic.is_some());
        assert!(tracks_findings(&declaration, "album_schema_invalid")
            .iter()
            .any(|finding| finding.severity == AlbumIssueSeverity::Error));
    }

    fn outline_album(fields_yaml: &str) -> super::AlbumDeclaration {
        parse(&format!(
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n{fields_yaml}---\n"
        ))
    }

    #[test]
    fn valid_outline_builds_and_exposes_effective_outline() {
        let declaration = outline_album(
            "    status:\n      values:\n        intro: Intro\n        what: What\n        macros: {label: Macros, parent: what}\n",
        );
        assert!(declaration.schema_diagnostic.is_none());
        assert!(!declaration.is_outline_held("status"));
        let outline =
            declaration.effective_outline("status").expect("outlined");
        assert!(outline.has_nesting());
        let order: Vec<&str> = outline
            .preorder()
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(order, ["intro", "what", "macros"]);
        assert!(tracks_findings(&declaration, "album_choice_parent_invalid")
            .is_empty());
    }

    #[test]
    fn flat_field_has_no_effective_outline() {
        let declaration = outline_album("    status: {values: {a: A, b: B}}\n");
        assert!(!declaration.is_outline_held("status"));
        assert!(declaration.effective_outline("status").is_none());
    }

    #[test]
    fn every_invalid_outline_holds_with_parent_key_path() {
        let cases = [
            (
                "unknown parent",
                "    status:\n      values:\n        child: {label: Child, parent: missing}\n",
                "child",
                "missing",
            ),
            (
                "self parent",
                "    status:\n      values:\n        a: {label: A, parent: a}\n",
                "a",
                "a",
            ),
            (
                "cycle",
                "    status:\n      values:\n        a: {label: A, parent: c}\n        b: {label: B, parent: a}\n        c: {label: C, parent: b}\n",
                "a",
                "cycle",
            ),
            (
                "list field",
                "    status:\n      list: true\n      values:\n        child: {label: Child, parent: root}\n        root: Root\n",
                "child",
                "list",
            ),
            (
                "non-string parent",
                "    status:\n      values:\n        child: {label: Child, parent: 42}\n        root: Root\n",
                "child",
                "number",
            ),
        ];
        for (name, fields_yaml, key, hint) in cases {
            let declaration = outline_album(fields_yaml);
            assert!(declaration.is_outline_held("status"), "case: {name}");
            assert!(
                declaration.effective_outline("status").is_none(),
                "case: {name}"
            );
            let findings =
                tracks_findings(&declaration, "album_choice_parent_invalid");
            assert!(!findings.is_empty(), "case: {name}");
            for finding in &findings {
                assert_eq!(
                    finding.key_path.as_deref(),
                    Some(
                        format!("record.fields.status.values.{key}.parent")
                            .as_str()
                    ),
                    "case: {name}"
                );
                assert!(
                    finding.message.contains("declare each child under"),
                    "case: {name}: {}",
                    finding.message
                );
            }
            // The message names the case-specific hint.
            assert!(
                findings
                    .iter()
                    .any(|finding| finding.message.contains(hint)),
                "case: {name} should name {hint:?}: {:?}",
                findings
                    .iter()
                    .map(|finding| &finding.message)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn deep_chain_beyond_cap_holds() {
        let mut yaml =
            "    status:\n      values:\n        n0: N0\n".to_owned();
        for index in 1..=18 {
            yaml.push_str(&format!(
                "        n{index}: {{label: N{index}, parent: n{}}}\n",
                index - 1
            ));
        }
        let declaration = outline_album(&yaml);
        assert!(declaration.is_outline_held("status"));
        let findings =
            tracks_findings(&declaration, "album_choice_parent_invalid");
        assert!(
            findings
                .iter()
                .any(|finding| finding.message.contains("16")),
            "{:?}",
            findings
                .iter()
                .map(|finding| &finding.message)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn unknown_parent_in_other_field_hints_single_field_rule() {
        let declaration = outline_album(
            "    a: {values: {shared: Shared}}\n    status:\n      values:\n        child: {label: Child, parent: shared}\n",
        );
        let findings =
            tracks_findings(&declaration, "album_choice_parent_invalid");
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("parents stay in one field"));
    }

    #[test]
    fn description_findings_cover_missing_invalid_and_long_copy() {
        let missing = parse(
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status:\n      values:\n        draft: Draft\n        ready: Ready\n        cut: Cut\n    note: {}\n---\n",
        );
        assert!(missing.schema_diagnostic.is_none());
        assert!(missing.record_type.is_some());
        let findings =
            tracks_findings(&missing, "album_choice_description_missing");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, AlbumIssueSeverity::Warning);
        assert_eq!(findings[0].line_number, Some(7));
        assert_eq!(
            findings[0].key_path.as_deref(),
            Some("record.fields.status.values")
        );
        assert_eq!(
            findings[0].message,
            "field \"status\" has 3 choices without a description (draft, ready, cut); add one sentence each: what qualifies, and how it differs from its neighbours"
        );
        assert!(tracks_findings(&missing, "album_field_description_invalid")
            .is_empty());
        let missing_fields =
            tracks_findings(&missing, "album_field_description_missing");
        assert_eq!(missing_fields.len(), 1);
        assert_eq!(missing_fields[0].severity, AlbumIssueSeverity::Warning);
        assert_eq!(missing_fields[0].line_number, Some(6));
        assert_eq!(
            missing_fields[0].key_path.as_deref(),
            Some("record.fields")
        );
        assert_eq!(
            missing_fields[0].message,
            "2 fields have no description (status, note); add one sentence each: what belongs in the field and how to decide it"
        );

        let mixed = outline_album(
            "    status:\n      values:\n        seed:\n          label: Seed\n          description: 42\n        ok: Ok\n",
        );
        let invalid =
            tracks_findings(&mixed, "album_choice_description_invalid");
        assert_eq!(invalid.len(), 1);
        assert_eq!(invalid[0].line_number, Some(10));
        assert_eq!(
            invalid[0].key_path.as_deref(),
            Some("record.fields.status.values.seed.description")
        );
        assert_eq!(
            invalid[0].message,
            "the description of \"seed\" must be one line of plain text"
        );
        let missing =
            tracks_findings(&mixed, "album_choice_description_missing");
        assert_eq!(missing.len(), 1);
        assert!(missing[0].message.contains("(ok)"));
        assert!(!missing[0].message.contains("seed"));

        let long = "x".repeat(super::DESCRIPTION_LIMIT + 1);
        let long_choice = outline_album(&format!(
            "    status:\n      values:\n        seed:\n          label: Seed\n          description: {long}\n"
        ));
        let findings =
            tracks_findings(&long_choice, "album_choice_description_long");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line_number, Some(10));
        assert!(findings[0].message.contains("at most 140 characters"));
        assert!(findings[0].message.contains("aim for 100"));
        assert!(tracks_findings(
            &long_choice,
            "album_choice_description_missing"
        )
        .is_empty());

        let field_cases = outline_album(&format!(
            "    status:\n      description: 7\n      values:\n        seed:\n          label: Seed\n          description: A title and a real one-sentence claim.\n    note:\n      description: {long}\n"
        ));
        let field_invalid =
            tracks_findings(&field_cases, "album_field_description_invalid");
        assert_eq!(field_invalid.len(), 1);
        assert_eq!(
            field_invalid[0].key_path.as_deref(),
            Some("record.fields.status.description")
        );
        assert_eq!(
            field_invalid[0].message,
            "the description of field \"status\" must be one line of plain text"
        );
        let field_long =
            tracks_findings(&field_cases, "album_field_description_long");
        assert_eq!(field_long.len(), 1);
        assert_eq!(
            field_long[0].key_path.as_deref(),
            Some("record.fields.note.description")
        );
        assert!(tracks_findings(
            &field_cases,
            "album_choice_description_missing"
        )
        .is_empty());
        assert!(tracks_findings(
            &field_cases,
            "album_field_description_missing"
        )
        .is_empty());

        let described = outline_album(
            "    status:\n      description: Climb Seed to Ready as it earns it.\n      values:\n        seed:\n          label: Seed\n          description: A title and a real one-sentence claim.\n        ready:\n          label: Ready\n          description: Revised and usable, not promised.\n",
        );
        assert!(described.schema_diagnostic.is_none());
        assert!(tracks_findings(
            &described,
            "album_choice_description_missing"
        )
        .is_empty());
        assert!(tracks_findings(
            &described,
            "album_choice_description_invalid"
        )
        .is_empty());
        assert!(
            tracks_findings(&described, "album_field_description_invalid")
                .is_empty()
        );
        assert!(
            tracks_findings(&described, "album_field_description_missing")
                .is_empty()
        );
    }

    #[test]
    fn flow_style_description_findings_fall_back_to_the_field_line() {
        let declaration = outline_album(
            "    status: {values: {draft: Draft, ready: Ready}}\n",
        );
        let findings =
            tracks_findings(&declaration, "album_choice_description_missing");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line_number, Some(5));
        assert_eq!(
            findings[0].key_path.as_deref(),
            Some("record.fields.status.values")
        );
    }

    #[test]
    fn album_rule_errors_and_require_warning_surface_exact_codes() {
        let invalid = outline_album(
            "    kind:\n      values:\n        a: {label: A, rules: {set: {dt: today}}}\n    dt: {values: date}\n",
        );
        assert!(invalid.record_type.is_none());
        let diag = invalid.schema_diagnostic.as_ref().unwrap();
        assert_eq!(
            diag.code,
            crate::native::records::RecordDiagnosticCode::RuleValueInvalid
        );
        let errors: Vec<_> = invalid
            .findings
            .iter()
            .filter(|finding| finding.code == "album_rule_value_invalid")
            .collect();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].severity, AlbumIssueSeverity::Error);

        let warned = outline_album(
            "    kind:\n      description: Kind of note.\n      values:\n        a:\n          label: A\n          description: Type A.\n          rules:\n            require: [url]\n    url:\n      description: Reference URL.\n      required: true\n      values: url\n",
        );
        assert!(warned.schema_diagnostic.is_none());
        assert!(warned.record_type.is_some());
        let req_warnings: Vec<_> = warned
            .findings
            .iter()
            .filter(|finding| {
                finding.code == "album_rule_require_already_required"
            })
            .collect();
        assert_eq!(req_warnings.len(), 1);
        assert_eq!(req_warnings[0].severity, AlbumIssueSeverity::Warning);
    }

    #[test]
    fn walk_by_false_is_disabled_root_defaults_to_area_and_validates_walk_by_true(
    ) {
        use super::WalkBySelection;
        use crate::native::albums::report::schema_fingerprint;

        let disabled = parse_album_declaration(
            Path::new("journal.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "parent: \"[[root]]\"\n",
                "walk_by: false\n",
                "record:\n",
                "  noun: entry\n",
                "  fields:\n",
                "    area: {required: true, values: area}\n",
                "    status: {values: {open: Open}}\n",
                "---\n",
            ),
        )
        .unwrap();
        assert_eq!(disabled.walk_by, None);
        assert!(disabled.walk_by_authored);
        assert_eq!(disabled.walk_by_selection(), WalkBySelection::Disabled);
        assert!(
            !disabled
                .findings
                .iter()
                .any(|f| f.code.starts_with("album_walk")),
            "{:?}",
            disabled.findings
        );
        assert_eq!(disabled.resolve_effective_walk(true), (None, "disabled"));

        let root_absent = parse_album_declaration(
            Path::new("journal.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "parent: \"[[root]]\"\n",
                "record:\n",
                "  noun: entry\n",
                "  fields:\n",
                "    area: {required: true, values: area}\n",
                "    status: {values: {open: Open}}\n",
                "---\n",
            ),
        )
        .unwrap();
        assert!(root_absent.is_root_album_candidate());
        assert_eq!(root_absent.walk_by_selection(), WalkBySelection::Absent);
        assert_eq!(
            root_absent.resolve_effective_walk(true),
            (Some("area"), "root_default")
        );
        assert_eq!(root_absent.resolve_effective_walk(false), (None, "none"));

        let record_type = root_absent.record_type.as_ref().unwrap();
        let plural = root_absent.plural.as_deref();
        assert_ne!(
            schema_fingerprint(
                record_type,
                plural,
                &WalkBySelection::Disabled,
                &root_absent.tracks,
                None
            ),
            schema_fingerprint(
                record_type,
                plural,
                &WalkBySelection::Absent,
                &root_absent.tracks,
                None
            )
        );

        let by_root = parse_album_declaration(
            Path::new("journal.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "parent: \"[[root]]\"\n",
                "record:\n",
                "  noun: entry\n",
                "  fields:\n",
                "    root: {required: true, values: root}\n",
                "---\n",
            ),
        )
        .unwrap();
        assert!(by_root.is_root_album_candidate());
        assert_eq!(
            by_root.resolve_effective_walk(true),
            (Some("root"), "root_default")
        );
        assert_eq!(by_root.resolve_effective_walk(false), (None, "none"));

        let root_authored = parse_album_declaration(
            Path::new("journal.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "parent: \"[[root]]\"\n",
                "walk_by: area\n",
                "record:\n",
                "  noun: entry\n",
                "  fields:\n",
                "    area: {required: true, values: area}\n",
                "---\n",
            ),
        )
        .unwrap();
        assert_eq!(root_authored.walk_by.as_deref(), Some("area"));
        assert_eq!(
            root_authored.resolve_effective_walk(true),
            (Some("area"), "authored")
        );
        assert!(
            root_authored
                .findings
                .iter()
                .all(|f| !f.code.starts_with("album_walk")),
            "{:?}",
            root_authored.findings
        );

        let walk_by_true = parse_album_declaration(
            Path::new("journal.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "walk_by: true\n",
                "record:\n",
                "  noun: entry\n",
                "  fields:\n",
                "    status: {values: {open: Open}}\n",
                "---\n",
            ),
        )
        .unwrap();
        assert_eq!(walk_by_true.walk_by_selection(), WalkBySelection::Absent);
        assert!(walk_by_true.walk_by_authored);
        assert!(
            walk_by_true
                .findings
                .iter()
                .any(|f| f.code == "album_walk_by_invalid"),
            "{:?}",
            walk_by_true.findings
        );
    }
}
