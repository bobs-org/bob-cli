//! Authoritative note-kind and property-owner classification for props.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use chrono::NaiveDate;
use serde::Serialize;

use crate::native::{
    intentions::subject::NoteSubject,
    projects::{
        frontmatter_is_album, frontmatter_is_area, frontmatter_is_notebook,
        frontmatter_is_project, frontmatter_is_prose, frontmatter_type_names,
        parse_frontmatter,
    },
    records::{
        catalog::RecordCatalog,
        context::{RecordContext, RecordKindResolution},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoteKind {
    Day,
    Week,
    Quarter,
    Year,
    AllTime,
    Record,
    Track,
    Album,
    Bank,
    Root,
    Area,
    Project,
    Notebook,
    Reference,
    Prose,
    Note,
}

impl NoteKind {
    pub(crate) fn wire_name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Quarter => "quarter",
            Self::Year => "year",
            Self::AllTime => "all_time",
            Self::Record => "record",
            Self::Track => "track",
            Self::Album => "album",
            Self::Bank => "bank",
            Self::Root => "root",
            Self::Area => "area",
            Self::Project => "project",
            Self::Notebook => "notebook",
            Self::Reference => "reference",
            Self::Prose => "prose",
            Self::Note => "note",
        }
    }

    fn from_subject(subject: NoteSubject) -> Self {
        match subject {
            NoteSubject::Day(_) => Self::Day,
            NoteSubject::Period(
                crate::native::periods::calendar::PeriodId::Week { .. },
            ) => Self::Week,
            NoteSubject::Period(
                crate::native::periods::calendar::PeriodId::Quarter { .. },
            ) => Self::Quarter,
            NoteSubject::Period(
                crate::native::periods::calendar::PeriodId::Year(_),
            ) => Self::Year,
            NoteSubject::Period(
                crate::native::periods::calendar::PeriodId::AllTime,
            ) => Self::AllTime,
        }
    }

    fn is_temporal(self) -> bool {
        matches!(
            self,
            Self::Day | Self::Week | Self::Quarter | Self::Year | Self::AllTime
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Loose,
    Card,
    Identity,
    Derived,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PropertyRole {
    /// `None` means the schema needed to decide ownership is unavailable.
    pub(crate) role: Option<Role>,
    pub(crate) owner: Option<String>,
    pub(crate) editor: Option<String>,
    pub(crate) reason: Option<String>,
    pub(crate) diagnostic: Option<String>,
}

/// Why a collected number is read-only on one day note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CollectedNumber {
    pub(crate) source: String,
    pub(crate) day: NaiveDate,
}

/// Whether `key` already has a meaning on a daily note, so a daily number may
/// not take it as its property name: keys Bob owns there, the keys the daily
/// template and Obsidian write, and keys Bob reads from any note.
pub(crate) fn day_property_has_meaning(key: &str) -> bool {
    matches!(
        key,
        "album"
            | "aliases"
            | "color"
            | "created"
            | "cssclass"
            | "cssclasses"
            | "date"
            | "event"
            | "event_id"
            | "id"
            | "month"
            | "offclock"
            | "offclock_types"
            | "open_task_count"
            | "ready_cap"
            | "root"
            | "sase_project"
            | "scheduled"
            | "status"
            | "tags"
            | "task_count"
            | "task_refresh"
            | "template"
            | "theme"
            | "title"
    ) || temporal_context(NoteKind::Day).classify(key).role != Some(Role::Loose)
}

/// Resolved per-note ownership context shared by show and update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoleContext {
    pub(crate) note_kind: NoteKind,
    pub(crate) record_fields: Option<BTreeSet<String>>,
    /// Reference task ownership is local evidence from the managed embed or
    /// legacy `^ref` tracker; this deliberately does not trigger a library walk.
    pub(crate) reference_has_task: bool,
    /// Daily numbers `bob stats collect` owns on this day note, by property.
    pub(crate) collected_numbers: BTreeMap<String, CollectedNumber>,
    /// Any nonempty diagnostic makes writes unsafe until discovery succeeds.
    pub(crate) diagnostics: Vec<String>,
}

impl RoleContext {
    pub(crate) fn classify(&self, key: &str) -> PropertyRole {
        if self.note_kind == NoteKind::Root {
            if key == "type" {
                let mut role = loose();
                role.diagnostic = Some(format!(
                    "{} is the untyped vault root; identity is its path — remove `type:`",
                    crate::native::vault_root::path()
                ));
                return role;
            }
            if key == "parent" {
                let mut role = loose();
                role.diagnostic = Some(format!(
                    "{} is where every parent chain ends — remove `parent:`",
                    crate::native::vault_root::path()
                ));
                return role;
            }
        }
        if key == "type" {
            return locked(
                Role::Identity,
                "Defines the note's kind; change it in YAML (y).",
            );
        }
        if matches!(self.note_kind, NoteKind::Record | NoteKind::Album)
            && key == "parent"
        {
            return locked(
                Role::Identity,
                "`parent` establishes the record or album's canonical home.",
            );
        }
        if self.note_kind == NoteKind::Album && key == "title" {
            return locked(
                Role::Identity,
                "`title` identifies the album and its schema source.",
            );
        }
        if self.note_kind == NoteKind::Reference {
            match key {
                "id" => {
                    return locked(
                        Role::Identity,
                        "Follows the file stem; rename the reference with `bob ref rename`.",
                    );
                }
                "ref_type" => {
                    return locked(
                        Role::Identity,
                        "Follows the library folder its PDF lives in.",
                    );
                }
                "status" if self.reference_has_task => {
                    return owned_derived(
                        "reading task",
                        "Mirrors the reading task's checkbox.",
                    );
                }
                "parent" if self.reference_has_task => {
                    return owned_derived(
                        "reading task",
                        "Projected from where the reading task lives; change it with bob ref reparent.",
                    );
                }
                "source_pdf" | "source_pdf_sha256" | "pipeline_version" => {
                    return owned_derived(
                        "Highlights sync",
                        "Sync bookkeeping; `bob ref scan` maintains it.",
                    );
                }
                "audio" | "return_links" | "earlier" | "recaptured"
                | "source_markdown" | "narrator" | "duration_minutes" => {
                    let owner = if matches!(key, "earlier" | "recaptured") {
                        "reread lineage"
                    } else {
                        "reference importer"
                    };
                    return owned_derived(
                        owner,
                        "The reference importer or reread lineage maintains this field.",
                    );
                }
                "duration_seconds" | "video_format" | "shared_at_seconds" => {
                    return owned_derived(
                        "reference importer",
                        "The video reference importer derives this field from its YouTube source.",
                    );
                }
                "agent" | "agent_url" => {
                    return owned_derived(
                        "reference importer",
                        "The reference importer maintains producer attribution; edit it through the capture source.",
                    );
                }
                "source_chapters" => {
                    return owned_derived(
                        "book birth",
                        "Derived read-only chapters.json pointer; the book birth plan maintains it.",
                    );
                }
                "source_note" | "source_block" | "source_blocks"
                | "source_id" | "source_path" | "source_line_start"
                | "source_line_end" => {
                    return owned_derived(
                        "Zorg migration",
                        "`bob ref migrate-zorg` maintains this source provenance.",
                    );
                }
                "event" | "event_id" | "meeting_start" | "meeting_end"
                | "notes_producer" => {
                    return owned_derived(
                        "bob ref meet",
                        "`bob ref meet` maintains this meeting metadata.",
                    );
                }
                _ if key.starts_with("highlights_") => {
                    return owned_derived(
                        "Highlights sync",
                        "Sync bookkeeping; `bob ref scan` maintains it.",
                    );
                }
                _ => {}
            }
        }
        if self.note_kind.is_temporal() && key == "parent" {
            return PropertyRole {
                role: Some(Role::Derived),
                owner: Some("periods".to_owned()),
                editor: None,
                reason: Some(
                    "Bob derives this parent link from the canonical day or period hierarchy."
                        .to_owned(),
                ),
                diagnostic: None,
            };
        }
        if self.note_kind == NoteKind::Day
            && let Some(number) = self.collected_numbers.get(key)
        {
            return owned_derived(
                "bob stats collect",
                &format!(
                    "Collected from `{}`; recount it with `bob stats collect -r {} -R`.",
                    number.source, number.day
                ),
            );
        }
        // Tracks are bob-owned projections: every key is bob-owned
        // and read-only, so the Properties cabinet never invites an edit.
        if self.note_kind == NoteKind::Track {
            return locked(
                Role::Derived,
                "Track pages are generated by `bob albums sync`; edit the records, not this page.",
            );
        }
        if matches!(key, "task_count" | "open_task_count") {
            let mut role = loose();
            role.reason = Some(
                "Retired count — nothing maintains it; Ctrl+D removes it"
                    .to_owned(),
            );
            return role;
        }
        if is_derived_key(key)
            || (self.note_kind == NoteKind::Project
                && matches!(key, "status" | "scheduled"))
        {
            return derived_role(key, self.note_kind);
        }
        if self.note_kind.is_temporal()
            && matches!(key, "intentions" | "summary" | "reflection")
        {
            return card("intentions");
        }
        if self.note_kind == NoteKind::Album
            && matches!(key, "record" | "walk_by" | "prose")
        {
            return card("album");
        }
        if self.note_kind == NoteKind::Bank && key == "bank" {
            return card("bank");
        }
        if self.note_kind == NoteKind::Record {
            if let Some(fields) = &self.record_fields {
                if fields.contains(key) {
                    return card("record");
                }
            } else {
                return PropertyRole {
                    role: None,
                    owner: None,
                    editor: None,
                    reason: None,
                    diagnostic: self.diagnostics.first().cloned().or_else(|| {
                        Some("record schema could not be resolved; property ownership is unknown".to_owned())
                    }),
                };
            }
        }
        if self.note_kind == NoteKind::Note
            && let Some(diagnostic) = self.diagnostics.first()
        {
            return PropertyRole {
                role: None,
                owner: None,
                editor: None,
                reason: None,
                diagnostic: Some(diagnostic.clone()),
            };
        }
        loose()
    }

    pub(crate) fn writes_are_safe(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

/// Resolve note kinds and roles that are fully described by the note path or
/// its own frontmatter, without discovering the vault-wide record registry.
pub(crate) fn resolve_note_context_without_discovery(
    vault: &Path,
    ref_dir: &Path,
    relative_path: &str,
    markdown: &str,
) -> Option<RoleContext> {
    if let Some(subject) = NoteSubject::canonical(relative_path) {
        return Some(temporal_context(NoteKind::from_subject(subject)));
    }
    if relative_path.replace('\\', "/") == "bank.md" {
        return Some(temporal_context(NoteKind::Bank));
    }
    if crate::native::vault_root::is_vault_root_path(relative_path) {
        return Some(temporal_context(NoteKind::Root));
    }

    let frontmatter = parse_frontmatter(markdown)?;
    if frontmatter_is_album(&frontmatter) {
        return Some(temporal_context(NoteKind::Album));
    }
    if frontmatter_is_area(&frontmatter) {
        return Some(temporal_context(NoteKind::Area));
    }
    if frontmatter_is_project(&frontmatter) {
        return Some(temporal_context(NoteKind::Project));
    }
    if frontmatter_is_notebook(&frontmatter) {
        return Some(temporal_context(NoteKind::Notebook));
    }
    if frontmatter_is_prose(&frontmatter) {
        return Some(temporal_context(NoteKind::Prose));
    }

    let type_names = frontmatter_type_names(&frontmatter);
    // Tracks are bob-owned projections (`type: [[track]]`); every key
    // is read-only. Path identity is enforced by the track_sync writer,
    // so the props layer classifies by type alone.
    if type_names.iter().any(|name| name == "track") {
        return Some(temporal_context(NoteKind::Track));
    }
    let path = Path::new(relative_path);
    let member_path = std::fs::canonicalize(vault)
        .unwrap_or_else(|_| vault.to_path_buf())
        .join(path);
    let canonical_ref_dir = std::fs::canonicalize(ref_dir)
        .unwrap_or_else(|_| ref_dir.to_path_buf());
    if !type_names.iter().any(|name| name == "ref")
        || !crate::native::ref_library::is_library_member_path(
            &canonical_ref_dir,
            &member_path,
        )
    {
        return None;
    }

    let document = super::document::PropsDocument::parse(markdown);
    let body = &markdown[document.body_range.clone()];
    let reference_has_task = crate::native::ref_tasks::find_managed_embed(body)
        .is_some()
        || !crate::native::ref_tasks::find_trackers(body).is_empty();
    Some(RoleContext {
        note_kind: NoteKind::Reference,
        record_fields: None,
        reference_has_task,
        collected_numbers: Default::default(),
        diagnostics: Vec::new(),
    })
}

/// Resolve kinds from Bob's established classifiers and canonical indexes.
/// `records` must belong to `vault`; a partial registry is carried as a
/// diagnostic so a caller can report it and refuse dependent writes.
pub(crate) fn resolve_note_context(
    vault: &Path,
    ref_dir: &Path,
    relative_path: &str,
    markdown: &str,
    records: &RecordContext,
) -> RoleContext {
    if let Some(subject) = NoteSubject::canonical(relative_path) {
        return temporal_context(NoteKind::from_subject(subject));
    }

    let mut diagnostics = Vec::new();
    let path = Path::new(relative_path);
    if relative_path.replace('\\', "/") == "bank.md" {
        return RoleContext {
            note_kind: NoteKind::Bank,
            record_fields: None,
            reference_has_task: false,
            collected_numbers: Default::default(),
            diagnostics,
        };
    }
    if crate::native::vault_root::is_vault_root_path(relative_path) {
        return RoleContext {
            note_kind: NoteKind::Root,
            record_fields: None,
            reference_has_task: false,
            collected_numbers: Default::default(),
            diagnostics,
        };
    }

    let frontmatter = parse_frontmatter(markdown);
    if let Some(frontmatter) = frontmatter.as_ref() {
        let canonical_album = records.album_claims().iter().any(|album| {
            album.declaration.path == relative_path.replace('\\', "/")
        });
        if canonical_album || frontmatter_is_album(frontmatter) {
            return RoleContext {
                note_kind: NoteKind::Album,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        if frontmatter_is_area(frontmatter) {
            return RoleContext {
                note_kind: NoteKind::Area,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        if frontmatter_is_project(frontmatter) {
            return RoleContext {
                note_kind: NoteKind::Project,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        if frontmatter_is_notebook(frontmatter) {
            return RoleContext {
                note_kind: NoteKind::Notebook,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        if frontmatter_is_prose(frontmatter) {
            return RoleContext {
                note_kind: NoteKind::Prose,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        let type_names = frontmatter_type_names(frontmatter);
        // Tracks are bob-owned projections (`type: [[track]]`); every
        // key is read-only. Path identity is enforced by the track_sync
        // writer, so the props layer classifies by type alone.
        if type_names.iter().any(|name| name == "track") {
            return RoleContext {
                note_kind: NoteKind::Track,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        let member_path = std::fs::canonicalize(vault)
            .unwrap_or_else(|_| vault.to_path_buf())
            .join(path);
        let canonical_ref_dir = std::fs::canonicalize(ref_dir)
            .unwrap_or_else(|_| ref_dir.to_path_buf());
        if type_names.iter().any(|name| name == "ref")
            && crate::native::ref_library::is_library_member_path(
                &canonical_ref_dir,
                &member_path,
            )
        {
            let document = super::document::PropsDocument::parse(markdown);
            let body = &markdown[document.body_range.clone()];
            let reference_has_task =
                crate::native::ref_tasks::find_managed_embed(body).is_some()
                    || !crate::native::ref_tasks::find_trackers(body)
                        .is_empty();
            return RoleContext {
                note_kind: NoteKind::Reference,
                record_fields: None,
                reference_has_task,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }

        // Canonical Record Notes all use [[record]]. Their album folder,
        // not that shared type name, selects the schema. An unresolved
        // canonical record must never expose its fields as loose properties.
        if type_names.iter().any(|name| name == "record") {
            let resolved = if records.registry().is_for_target(vault) {
                let folder = path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                resolve_record_kind(vault, path, &[folder.to_owned()], records)
            } else {
                Some((None, Some(
                    "record schema registry belongs to a different vault; property ownership is unresolved".to_owned(),
                )))
            };
            let (record_fields, unresolved) = resolved.unwrap_or((None, None));
            if record_fields.is_none() {
                diagnostics.push(unresolved.unwrap_or_else(|| {
                    "record schema could not be resolved from the canonical album folder".to_owned()
                }));
            }
            return RoleContext {
                note_kind: NoteKind::Record,
                record_fields,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }

        if !records.registry().is_for_target(vault)
            && type_names.iter().any(|name| {
                path.parent().is_some_and(|parent| {
                    parent.file_name().is_some_and(|folder| {
                        folder.to_string_lossy().eq_ignore_ascii_case(name)
                    })
                })
            })
        {
            diagnostics.push(
                "record schema registry belongs to a different vault; property ownership is unresolved"
                    .to_owned(),
            );
            return RoleContext {
                note_kind: NoteKind::Record,
                record_fields: None,
                reference_has_task: false,
                collected_numbers: Default::default(),
                diagnostics,
            };
        }
        if let Some((kind, unresolved)) =
            resolve_record_kind(vault, path, &type_names, records)
        {
            match kind {
                Some(record_fields) => {
                    return RoleContext {
                        note_kind: NoteKind::Record,
                        record_fields: Some(record_fields),
                        reference_has_task: false,
                        collected_numbers: Default::default(),
                        diagnostics,
                    };
                }
                None => {
                    diagnostics.push(unresolved.unwrap_or_else(|| {
                        "record schema could not be resolved".to_owned()
                    }));
                    return RoleContext {
                        note_kind: NoteKind::Record,
                        record_fields: None,
                        reference_has_task: false,
                        collected_numbers: Default::default(),
                        diagnostics,
                    };
                }
            }
        }
        let has_custom_type = type_names.iter().any(|name| {
            !matches!(
                name.as_str(),
                "area"
                    | "project"
                    | "notebook"
                    | "idea_note"
                    | "album"
                    | "record"
                    | "ref"
                    | "article"
                    | "prose"
                    | "mail"
                    | "done"
                    | "day"
            )
        });
        if has_custom_type
            && !matches!(
                &records.registry().health,
                crate::native::albums::registry::DiscoveryHealth::Complete
            )
        {
            diagnostics.push(
                "record schema discovery is incomplete; this custom note type may own properties"
                    .to_owned(),
            );
        }
    }

    RoleContext {
        note_kind: NoteKind::Note,
        record_fields: None,
        reference_has_task: false,
        collected_numbers: Default::default(),
        diagnostics,
    }
}

fn temporal_context(note_kind: NoteKind) -> RoleContext {
    RoleContext {
        note_kind,
        record_fields: None,
        reference_has_task: false,
        collected_numbers: Default::default(),
        diagnostics: Vec::new(),
    }
}

fn resolve_record_kind(
    vault: &Path,
    path: &Path,
    type_names: &[String],
    records: &RecordContext,
) -> Option<(Option<BTreeSet<String>>, Option<String>)> {
    for type_name in type_names {
        match records.resolve(type_name) {
            RecordKindResolution::Valid { kind, health, .. } => {
                let expected_dir = Path::new(&kind.record_type().dir);
                if path.parent() != Some(expected_dir) {
                    continue;
                }
                if !matches!(
                    health,
                    crate::native::albums::registry::DiscoveryHealth::Complete
                ) {
                    return Some((
                        None,
                        Some(
                            "record schema discovery is incomplete".to_owned(),
                        ),
                    ));
                }
                let mut catalog = RecordCatalog::new(vault);
                let folder = catalog.folder(&kind.record_type().dir);
                if folder.notes().iter().any(|note| note.relative_path == path)
                {
                    let fields = kind
                        .record_type()
                        .fields
                        .iter()
                        .map(|field| field.key.clone())
                        .collect();
                    return Some((Some(fields), None));
                }
                return Some((
                    None,
                    Some(format!(
                        "{} is in record folder `{}` but is absent from the canonical record index",
                        path.display(),
                        kind.record_type().dir
                    )),
                ));
            }
            RecordKindResolution::Invalid { paths, .. } => {
                if potential_record_folder(path, &paths) {
                    return Some((
                        None,
                        Some(format!(
                            "record type `{type_name}` has an invalid album schema; property ownership is unresolved"
                        )),
                    ));
                }
            }
            RecordKindResolution::DiscoveryIncomplete { errors } => {
                if path.parent().is_some_and(|parent| {
                    parent.file_name().is_some_and(|name| {
                        name.to_string_lossy().eq_ignore_ascii_case(type_name)
                    })
                }) {
                    return Some((
                        None,
                        Some(format!(
                            "record schema discovery failed: {}",
                            errors.join("; ")
                        )),
                    ));
                }
            }
            RecordKindResolution::Unclaimed { .. } => {}
        }
    }
    None
}

fn potential_record_folder(path: &Path, album_paths: &[String]) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    album_paths.iter().any(|album_path| {
        Path::new(album_path)
            .file_stem()
            .is_some_and(|stem| Some(stem) == parent.file_name())
    })
}

/// Derived patterns are audited from the current frontmatter writers:
/// `intentions::write`, `periods::draft`, and `periods::migrate_intentions`
/// write the digest/drafted markers, while `periods::note` carries them across
/// rewrites; the Zorg migration and Gmail archive paths own `zorg_*` and
/// `generated_from_zorg*`; reference sync/attach/overwrite own the write-once
/// `source_markdown` pointer; `bob task archive` owns `done_tasks`; the
/// retired `task_count`/`open_task_count` keys stay loose; `bob projects
/// sync` owns project `status`/`scheduled`. `created` and `template` stay
/// loose: a creation default alone does not make a field derived.
fn is_derived_key(key: &str) -> bool {
    key.ends_with("_digest")
        || key.ends_with("_drafted")
        || key.starts_with("review_")
        || key.starts_with("zorg_")
        || key.starts_with("generated_from_zorg")
        || key == "done_tasks"
}

fn derived_role(key: &str, note_kind: NoteKind) -> PropertyRole {
    let (owner, reason) = if key == "source_markdown"
        && note_kind == NoteKind::Reference
    {
        (
            "reference importer",
            "the reference importer points this key at write-once saved source Markdown.",
        )
    } else if key.starts_with("zorg_") || key.starts_with("generated_from_zorg")
    {
        (
            "Zorg importer",
            "the importer records source lineage and generated-note status here.",
        )
    } else if key == "done_tasks" {
        (
            "task archive",
            "Pairs this note with its done/ archive — managed by bob task archive",
        )
    } else if note_kind == NoteKind::Project
        && matches!(key, "status" | "scheduled")
    {
        (
            "projects",
            if key == "status" {
                "Mirrors the ^prj checkbox — close, cancel, or reopen ^prj."
            } else {
                "Belongs on the ^prj line; bob projects sync moves it for open projects"
            },
        )
    } else if key.ends_with("_digest")
        || key.ends_with("_drafted")
        || key.starts_with("review_")
    {
        (
            "intentions",
            "Bob derives review and drafted markers from the intention-card workflow.",
        )
    } else {
        (
            "Bob",
            "Bob derives this metadata; edit the source or use its owning command.",
        )
    };
    PropertyRole {
        role: Some(Role::Derived),
        owner: Some(owner.to_owned()),
        editor: None,
        reason: Some(reason.to_owned()),
        diagnostic: None,
    }
}

fn locked(role: Role, reason: &str) -> PropertyRole {
    PropertyRole {
        role: Some(role),
        owner: None,
        editor: None,
        reason: Some(reason.to_owned()),
        diagnostic: None,
    }
}

fn owned_derived(owner: &str, reason: &str) -> PropertyRole {
    PropertyRole {
        role: Some(Role::Derived),
        owner: Some(owner.to_owned()),
        editor: None,
        reason: Some(reason.to_owned()),
        diagnostic: None,
    }
}

fn card(owner: &str) -> PropertyRole {
    PropertyRole {
        role: Some(Role::Card),
        owner: Some(owner.to_owned()),
        editor: Some("=".to_owned()),
        reason: None,
        diagnostic: None,
    }
}

fn loose() -> PropertyRole {
    PropertyRole {
        role: Some(Role::Loose),
        owner: Some("props".to_owned()),
        editor: None,
        reason: None,
        diagnostic: None,
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::{
        resolve_note_context, resolve_note_context_without_discovery, NoteKind,
        NoteSubject, RecordContext, Role, RoleContext,
    };

    fn context(note_kind: NoteKind, fields: Option<&[&str]>) -> RoleContext {
        RoleContext {
            note_kind,
            record_fields: fields.map(|fields| {
                fields
                    .iter()
                    .map(|field| (*field).to_owned())
                    .collect::<BTreeSet<_>>()
            }),
            reference_has_task: false,
            collected_numbers: Default::default(),
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn roles_enforce_identity_derived_and_single_card_owners() {
        let day = context(NoteKind::Day, None);
        assert_eq!(day.classify("type").role, Some(Role::Identity));
        assert_eq!(day.classify("parent").role, Some(Role::Derived));
        assert_eq!(
            day.classify("summary").owner.as_deref(),
            Some("intentions")
        );
        assert_eq!(day.classify("summary_drafted").role, Some(Role::Derived));
        assert_eq!(day.classify("created").role, Some(Role::Loose));

        let reference = context(NoteKind::Reference, None);
        assert_eq!(reference.classify("id").role, Some(Role::Identity));
        assert_eq!(reference.classify("ref_type").role, Some(Role::Identity));
        assert_eq!(
            reference.classify("source_markdown").role,
            Some(Role::Derived)
        );
        assert_eq!(
            reference.classify("source_pdf").owner.as_deref(),
            Some("Highlights sync")
        );
        for key in ["agent", "agent_url"] {
            let role = reference.classify(key);
            assert_eq!(role.role, Some(Role::Derived), "{key}");
            assert_eq!(
                role.owner.as_deref(),
                Some("reference importer"),
                "{key}"
            );
            assert_eq!(role.editor, None, "{key}");
            assert!(
                context(NoteKind::Note, None).classify(key).role
                    != Some(Role::Derived)
            );
        }
        for key in ["duration_seconds", "video_format", "shared_at_seconds"] {
            let role = reference.classify(key);
            assert_eq!(role.role, Some(Role::Derived), "{key}");
            assert_eq!(
                role.owner.as_deref(),
                Some("reference importer"),
                "{key}"
            );
            assert_eq!(role.editor, None, "{key}");
        }
        assert_eq!(
            reference.classify("highlights_marker_hash").role,
            Some(Role::Derived)
        );
        assert_eq!(reference.classify("status").role, Some(Role::Loose));
        assert_eq!(reference.classify("parent").role, Some(Role::Loose));
        assert_eq!(reference.classify("title").role, Some(Role::Loose));
        assert_eq!(reference.classify("custom").role, Some(Role::Loose));
        let mut tracked_reference = reference.clone();
        tracked_reference.reference_has_task = true;
        assert_eq!(
            tracked_reference.classify("status").role,
            Some(Role::Derived)
        );
        assert_eq!(
            tracked_reference.classify("parent").owner.as_deref(),
            Some("reading task")
        );

        let album = context(NoteKind::Album, None);
        assert_eq!(album.classify("parent").role, Some(Role::Identity));
        assert_eq!(album.classify("title").role, Some(Role::Identity));
        assert_eq!(album.classify("record").owner.as_deref(), Some("album"));
        for key in ["walk_by", "prose"] {
            assert_eq!(album.classify(key).role, Some(Role::Card), "{key}");
            assert_eq!(album.classify(key).owner.as_deref(), Some("album"));
            assert_eq!(album.classify(key).editor.as_deref(), Some("="));
        }
    }

    #[test]
    fn record_schema_fields_route_to_records_and_unknown_schema_is_not_loose() {
        let record = context(NoteKind::Record, Some(&["rating", "visited"]));
        assert_eq!(record.classify("rating").owner.as_deref(), Some("record"));
        assert_eq!(record.classify("rating").editor.as_deref(), Some("="));
        assert_eq!(record.classify("custom").role, Some(Role::Loose));

        let unknown = RoleContext {
            note_kind: NoteKind::Record,
            record_fields: None,
            reference_has_task: false,
            collected_numbers: Default::default(),
            diagnostics: vec!["album schema unreadable".to_owned()],
        };
        assert_eq!(unknown.classify("rating").role, None);
        assert!(unknown.classify("rating").diagnostic.is_some());
        assert!(!unknown.writes_are_safe());
    }

    #[test]
    fn wire_note_kind_names_are_stable() {
        assert_eq!(NoteKind::AllTime.wire_name(), "all_time");
        assert_eq!(NoteKind::Reference.wire_name(), "reference");
        assert_eq!(NoteKind::Bank.wire_name(), "bank");
        assert_eq!(NoteKind::Root.wire_name(), "root");
        assert_eq!(NoteKind::Track.wire_name(), "track");
    }

    #[test]
    fn track_keys_are_all_read_only() {
        let track = context(NoteKind::Track, None);
        for key in [
            "title",
            "album",
            "parent",
            "track_field",
            "track_value",
            "aliases",
            "custom",
        ] {
            let role = track.classify(key);
            assert_eq!(role.role, Some(Role::Derived), "{key:?}");
            assert_eq!(role.editor, None, "{key:?}");
        }
        assert_eq!(track.classify("type").role, Some(Role::Identity));
    }

    #[test]
    fn vault_root_matches_by_exact_path_before_frontmatter() {
        let temp = tempfile::tempdir().expect("fixture vault");
        let vault = temp.path();
        let ref_dir = vault.join("ref");
        let records = RecordContext::discover(vault);
        // An area-typed `root.md` is still the vault root.
        let typed =
            "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n# Root\n";
        let resolved =
            resolve_note_context(vault, &ref_dir, "root.md", typed, &records);
        assert_eq!(resolved.note_kind, NoteKind::Root);
        assert_eq!(resolved.classify("summary").role, Some(Role::Loose));
        assert_eq!(resolved.classify("aliases").role, Some(Role::Loose));
        let type_role = resolved.classify("type");
        assert!(type_role.diagnostic.is_some(), "{type_role:?}");
        assert_eq!(
            type_role.diagnostic.as_deref(),
            Some("root.md is the untyped vault root; identity is its path — remove `type:`")
        );
        let parent_role = resolved.classify("parent");
        assert!(parent_role.diagnostic.is_some(), "{parent_role:?}");
        assert_eq!(
            parent_role.diagnostic.as_deref(),
            Some("root.md is where every parent chain ends — remove `parent:`")
        );
        // A nested namesake never claims the root.
        let nested = resolve_note_context(
            vault,
            &ref_dir,
            "sub/root.md",
            typed,
            &records,
        );
        assert_ne!(nested.note_kind, NoteKind::Root);

        // The discovery-free classifier agrees.
        let plain = resolve_note_context_without_discovery(
            vault, &ref_dir, "root.md", typed,
        )
        .expect("path identity needs no discovery");
        assert_eq!(plain.note_kind, NoteKind::Root);
        let nested_plain = resolve_note_context_without_discovery(
            vault,
            &ref_dir,
            "sub/root.md",
            typed,
        );
        assert!(nested_plain
            .is_none_or(|context| context.note_kind != NoteKind::Root));
    }

    #[test]
    fn canonical_temporal_subjects_use_the_existing_period_classifier() {
        assert_eq!(
            NoteKind::from_subject(
                NoteSubject::canonical("2026/20261122.md").unwrap()
            ),
            NoteKind::Day
        );
        assert_eq!(
            NoteKind::from_subject(
                NoteSubject::canonical("2026/2026-W47.md").unwrap()
            ),
            NoteKind::Week
        );
        assert_eq!(
            NoteKind::from_subject(
                NoteSubject::canonical("2026/2026-Q4.md").unwrap()
            ),
            NoteKind::Quarter
        );
        assert_eq!(
            NoteKind::from_subject(NoteSubject::canonical("2026.md").unwrap()),
            NoteKind::Year
        );
        assert_eq!(
            NoteKind::from_subject(
                NoteSubject::canonical("all_time.md").unwrap()
            ),
            NoteKind::AllTime
        );
        assert!(NoteSubject::canonical("notes/20261122.md").is_none());
    }

    #[test]
    fn self_describing_frontmatter_resolves_without_record_discovery() {
        let temp = tempfile::tempdir().expect("fixture vault");
        let vault = temp.path();
        let frontmatter = "---\ntype: [[project]]\n---\n";
        let resolved = resolve_note_context_without_discovery(
            vault,
            &vault.join("ref"),
            "dev.md",
            frontmatter,
        )
        .expect("project frontmatter is sufficient");

        assert_eq!(resolved.note_kind, NoteKind::Project);
        assert_eq!(resolved.classify("status").role, Some(Role::Derived));
        assert!(resolved.diagnostics.is_empty());
    }

    #[test]
    fn every_note_kind_classifies_card_and_prospective_keys() {
        for note_kind in [
            NoteKind::Day,
            NoteKind::Week,
            NoteKind::Quarter,
            NoteKind::Year,
            NoteKind::AllTime,
        ] {
            let temporal = context(note_kind, None);
            assert_eq!(temporal.classify("parent").role, Some(Role::Derived));
            assert_eq!(
                temporal.classify("intentions").owner.as_deref(),
                Some("intentions")
            );
        }

        let project = context(NoteKind::Project, None);
        let notebook = context(NoteKind::Notebook, None);
        let reference = context(NoteKind::Reference, None);
        let note = context(NoteKind::Note, None);
        assert_eq!(project.classify("created").role, Some(Role::Loose));
        assert_eq!(project.classify("template").role, Some(Role::Loose));
        assert_eq!(project.classify("status").role, Some(Role::Derived));
        assert_eq!(
            project.classify("status").owner.as_deref(),
            Some("projects")
        );
        assert_eq!(project.classify("scheduled").role, Some(Role::Derived));
        assert_eq!(project.classify("done_tasks").role, Some(Role::Derived));
        assert_eq!(
            project.classify("done_tasks").owner.as_deref(),
            Some("task archive")
        );
        assert_eq!(project.classify("task_count").role, Some(Role::Loose));
        assert_eq!(project.classify("open_task_count").role, Some(Role::Loose));
        assert_eq!(notebook.classify("created").role, Some(Role::Loose));
        assert_eq!(
            reference.classify("source_markdown").role,
            Some(Role::Derived)
        );
        assert_eq!(reference.classify("created").role, Some(Role::Loose));
        assert_eq!(note.classify("custom_new_key").role, Some(Role::Loose));
    }

    #[test]
    fn canonical_record_type_resolves_its_album_and_fails_closed_without_it() {
        let temp = tempfile::tempdir().expect("fixture vault");
        let vault = temp.path();
        let ref_dir = vault.join("ref");
        fs::write(vault.join("body.md"), "---\ntype: [[area]]\n---\n").unwrap();
        fs::write(
            vault.join("eat.md"),
            "---\ntype: [[album]]\nparent: [[body]]\nrecord:\n  noun: restaurant\n  fields:\n    rating:\n      values: number\n---\n",
        ).unwrap();
        fs::create_dir(vault.join("eat")).unwrap();
        let record = "---\ntype: \"[[record]]\"\nparent: \"[[eat]]\"\ntitle: Ramen\nrating: 5\n---\n";
        fs::write(vault.join("eat/ramen.md"), record).unwrap();
        let records = RecordContext::discover(vault);
        let resolved = resolve_note_context(
            vault,
            &ref_dir,
            "eat/ramen.md",
            record,
            &records,
        );
        assert_eq!(resolved.note_kind, NoteKind::Record);
        assert_eq!(resolved.classify("rating").role, Some(Role::Card));
        assert_eq!(
            resolved.classify("rating").owner.as_deref(),
            Some("record")
        );
        assert_eq!(resolved.classify("parent").role, Some(Role::Identity));
        assert!(resolved.writes_are_safe());

        // Neither a misplaced record nor a registry for another vault may
        // grant generic write access to schema-owned fields.
        for path in ["ramen.md", "elsewhere/ramen.md", "eat/nested/ramen.md"] {
            let unresolved =
                resolve_note_context(vault, &ref_dir, path, record, &records);
            assert_eq!(unresolved.note_kind, NoteKind::Record);
            assert_eq!(unresolved.classify("rating").role, None);
            assert!(!unresolved.writes_are_safe());
        }
        let other = tempfile::tempdir().unwrap();
        let foreign = RecordContext::discover(other.path());
        let unresolved = resolve_note_context(
            vault,
            &ref_dir,
            "eat/ramen.md",
            record,
            &foreign,
        );
        assert_eq!(unresolved.classify("rating").role, None);
        assert!(!unresolved.writes_are_safe());

        fs::write(vault.join("eat.md"), "---\ntype: [[album]]\nparent: [[body]]\nrecord:\n  noun: restaurant\n  fields: broken\n---\n").unwrap();
        let broken = RecordContext::discover(vault);
        let unresolved = resolve_note_context(
            vault,
            &ref_dir,
            "eat/ramen.md",
            record,
            &broken,
        );
        assert_eq!(unresolved.note_kind, NoteKind::Record);
        assert_eq!(unresolved.classify("rating").role, None);
        assert!(!unresolved.writes_are_safe());
    }

    #[test]
    fn resolver_uses_canonical_album_record_area_and_bank_rules() {
        fn write(root: &Path, relative: &str, text: &str) {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("fixture directories");
            }
            fs::write(path, text).expect("fixture note");
        }

        let temp = tempfile::tempdir().expect("fixture vault");
        let vault = temp.path();
        let ref_dir = vault.join("ref");
        fs::create_dir_all(&ref_dir).unwrap();
        write(vault, "body.md", "---\ntype: [[area]]\n---\n# Body\n");
        write(
            vault,
            "dev.md",
            "---\ntype: [[project]]\nparent: [[body]]\nroot: true\n---\n# Development\n",
        );
        write(
            vault,
            "eat.md",
            "---\ntype: [[album]]\nparent: [[dev]]\ntitle: Restaurants\nrecord:\n  noun: restaurant\n  fields:\n    rating:\n      values: number\n---\n# Restaurants\n",
        );
        write(vault, "notebook.md", "---\ntype: [[notebook]]\n---\n");
        write(vault, "ref/reference.md", "---\ntype: [[ref]]\n---\n");
        write(
            vault,
            "ref/papers/modern.md",
            "---\ntype: [[ref]]\nid: modern\n---\n# Modern\n\n![[reading#^ref-modern]]\n",
        );
        write(
            vault,
            "ref/papers/v1.md",
            "---\ntype: [[ref]]\nid: v1\n---\n- [ ] Read ^ref\n",
        );
        write(
            vault,
            "ref/papers/legacy.md",
            "---\ntype: [[ref]]\nid: legacy\n---\n# Legacy\n",
        );
        write(vault, "ai_ref.md", "---\ntype: [[ref]]\n---\n");
        write(
            vault,
            "ref/papers/excluded.assets/asset.md",
            "---\ntype: [[ref]]\n---\n",
        );
        write(vault, "ref_history/old.md", "---\ntype: [[ref]]\n---\n");
        let record = "---\ntype: [[restaurant]]\nparent: [[eat]]\ntitle: Ramen\nrating: 5\ncreated: 2026-11-22\n---\n# Ramen\n";
        write(vault, "eat/ramen.md", record);
        let bank = "---\nparent: [[cash]]\nbank: {accounts: {}}\n---\n# Bank\n";
        write(vault, "bank.md", bank);

        let records = RecordContext::discover(vault);
        let album = resolve_note_context(
            vault,
            &ref_dir,
            "eat.md",
            &fs::read_to_string(vault.join("eat.md")).unwrap(),
            &records,
        );
        assert_eq!(album.note_kind, NoteKind::Album);
        assert_eq!(album.classify("record").owner.as_deref(), Some("album"));
        assert_eq!(album.classify("parent").role, Some(Role::Identity));

        let record_context = resolve_note_context(
            vault,
            &ref_dir,
            "eat/ramen.md",
            record,
            &records,
        );
        assert_eq!(record_context.note_kind, NoteKind::Record);
        assert_eq!(
            record_context.classify("rating").owner.as_deref(),
            Some("record")
        );
        assert_eq!(
            record_context.classify("parent").role,
            Some(Role::Identity)
        );
        assert_eq!(record_context.classify("created").role, Some(Role::Loose));

        let bank_context =
            resolve_note_context(vault, &ref_dir, "bank.md", bank, &records);
        assert_eq!(bank_context.note_kind, NoteKind::Bank);
        assert_eq!(
            bank_context.classify("bank").owner.as_deref(),
            Some("bank")
        );
        assert_eq!(
            bank_context.classify("account_note").role,
            Some(Role::Loose)
        );

        let area = resolve_note_context(
            vault,
            &ref_dir,
            "body.md",
            &fs::read_to_string(vault.join("body.md")).unwrap(),
            &records,
        );
        assert_eq!(area.note_kind, NoteKind::Area);
        assert_eq!(area.classify("done_tasks").role, Some(Role::Derived));
        assert_eq!(area.classify("status").role, Some(Role::Loose));
        assert_eq!(area.classify("task_count").role, Some(Role::Loose));
        assert_eq!(area.classify("template").role, Some(Role::Loose));

        let bom_area = resolve_note_context(
            vault,
            &ref_dir,
            "body.md",
            "\u{feff}---\ntype: [[area]]\n---\n# Body\n",
            &records,
        );
        assert_eq!(bom_area.note_kind, NoteKind::Area);

        let project = resolve_note_context(
            vault,
            &ref_dir,
            "dev.md",
            &fs::read_to_string(vault.join("dev.md")).unwrap(),
            &records,
        );
        assert_eq!(project.note_kind, NoteKind::Project);

        let notebook = resolve_note_context(
            vault,
            &ref_dir,
            "notebook.md",
            &fs::read_to_string(vault.join("notebook.md")).unwrap(),
            &records,
        );
        assert_eq!(notebook.note_kind, NoteKind::Notebook);

        let reference = resolve_note_context(
            vault,
            &ref_dir,
            "ref/reference.md",
            &fs::read_to_string(vault.join("ref/reference.md")).unwrap(),
            &records,
        );
        assert_eq!(reference.note_kind, NoteKind::Reference);
        assert!(!reference.reference_has_task);
        assert_eq!(
            reference.classify("source_markdown").role,
            Some(Role::Derived)
        );

        let modern = resolve_note_context(
            vault,
            &ref_dir,
            "ref/papers/modern.md",
            &fs::read_to_string(vault.join("ref/papers/modern.md")).unwrap(),
            &records,
        );
        assert!(modern.reference_has_task);
        assert_eq!(modern.classify("status").role, Some(Role::Derived));
        assert_eq!(modern.classify("parent").role, Some(Role::Derived));
        let legacy = resolve_note_context(
            vault,
            &ref_dir,
            "ref/papers/legacy.md",
            &fs::read_to_string(vault.join("ref/papers/legacy.md")).unwrap(),
            &records,
        );
        assert!(!legacy.reference_has_task);
        assert_eq!(legacy.classify("status").role, Some(Role::Loose));
        let v1 = resolve_note_context(
            vault,
            &ref_dir,
            "ref/papers/v1.md",
            &fs::read_to_string(vault.join("ref/papers/v1.md")).unwrap(),
            &records,
        );
        assert!(v1.reference_has_task);
        for excluded in [
            "ai_ref.md",
            "ref/papers/excluded.assets/asset.md",
            "ref_history/old.md",
        ] {
            let note = fs::read_to_string(vault.join(excluded)).unwrap();
            assert_eq!(
                resolve_note_context(
                    vault, &ref_dir, excluded, &note, &records
                )
                .note_kind,
                NoteKind::Note,
                "{excluded} is outside ref list coverage"
            );
        }
    }
}
