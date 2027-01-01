//! Read-only vault providers for vault-aware completion slots.
//!
//! Every provider reuses the existing in-process scanners against the
//! [`Context`](super::context::Context) vault root, so completion can
//! never disagree with the command it completes. Providers only read:
//! no vault writes, no `git`, no network, no state files. The
//! read-only enforcement test in `tests/cli/completion/vault.rs`
//! proves it on a write-locked vault.
//!
//! A dependent slot with its prerequisite missing answers
//! `!message pass --route first` (or `pass --task first`) instead of
//! guessing.

use std::{collections::BTreeMap, ffi::OsStr, fs, path::Path, time::Duration};

use super::{context::Context, kinds::Kind, protocol};
use crate::native::records::schema::effective_description;
use crate::native::{
    capture, capture_drawers, capture_pomodoros, capture_targets, config,
    idea_notes, note_tasks, pomodoro,
};

/// Shown when a route-dependent slot has no `--route` yet.
pub(crate) const MISSING_ROUTE_MESSAGE: &str = "pass --route first";
/// Shown when `--drawer` has a route but no `--task` yet.
pub(crate) const MISSING_TASK_MESSAGE: &str = "pass --task first";
/// Shown when a record-dependent slot has no `TYPE` yet.
pub(crate) const MISSING_RECORD_TYPE_MESSAGE: &str = "pass TYPE first";

/// Answer one vault slot. Returns `None` when `kind` is not
/// vault-aware, so the presenter keeps its static decision.
pub(crate) fn vault_lines(
    kind: Kind,
    context: &Context,
) -> Option<Vec<String>> {
    match kind {
        Kind::Route => Some(routes(&context.bob_dir)),
        Kind::Section => Some(sections(context)),
        Kind::Task => Some(tasks(context)),
        Kind::Drawer => Some(drawers(context)),
        Kind::PomodoroRef => Some(pomodoros(context)),
        Kind::Plugin => Some(plugins(context)),
        Kind::Level => Some(levels()),
        Kind::Metric => Some(metrics()),
        Kind::RelationLabel => Some(relation_labels(context, true)),
        Kind::VisibleRelationLabel => Some(relation_labels(context, false)),
        Kind::ThemeName => Some(theme_names(context)),
        Kind::RecordType => Some(record_types(context)),
        Kind::RecordStem => Some(record_stems(context)),
        Kind::RecordSet => Some(record_sets(context)),
        Kind::VaultNote => Some(vault_notes(context)),
        Kind::ProseNote => Some(prose_notes(context)),
        Kind::ProseSnapshotVersion => {
            Some(prose_snapshot_versions(&context.bob_dir))
        }
        Kind::SnapshotVersion => Some(snapshot_versions(&context.bob_dir)),
        Kind::NotebookRoot => Some(notebook_roots(&context.bob_dir)),
        Kind::AlbumRoot => Some(album_roots(&context.bob_dir)),
        Kind::AreaNote => Some(area_notes(&context.bob_dir)),
        Kind::RootNote => Some(root_notes(&context.bob_dir)),
        Kind::AlbumParent => Some(album_parents(&context.bob_dir)),
        Kind::ReparentParent => Some(reparent_parents(&context.bob_dir)),
        Kind::ReferenceNote => Some(reference_notes(context)),
        Kind::AlbumStem => Some(album_stems(&context.bob_dir)),
        Kind::TaskTemplate => Some(task_templates()),
        Kind::GapPhrase => Some(gap_phrases(&context.bob_dir)),
        Kind::Choices | Kind::Dirs | Kind::Files(_) | Kind::FreeText => None,
    }
}

fn reparent_parents(bob_dir: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    for candidate in crate::native::parent_notes::parent_candidates(bob_dir) {
        let kind =
            crate::native::parent_notes::parent_kind_name(&candidate.kind);
        let help = format!("{kind} · {}", candidate.label);
        if let Some(line) = protocol::candidate_line(
            OsStr::new(&candidate.route),
            &help,
            "reparent parents",
            false,
        ) {
            lines.push(line);
        }
        for alias in candidate.aliases {
            if let Some(line) = protocol::candidate_line(
                OsStr::new(&alias),
                &format!("alias for {} · {help}", candidate.route),
                "reparent parents",
                false,
            ) {
                lines.push(line);
            }
        }
    }
    lines
}

fn reference_notes(context: &Context) -> Vec<String> {
    let ref_dir = crate::native::highlights_ref::configured_path_from(
        context.ref_dir.clone(),
        crate::native::highlights_ref::ENV_REF_DIR,
        "ref",
        &context.bob_dir,
    );
    let Ok(index) = crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: context.bob_dir.clone(),
            ref_dir,
            xlib_dir: context.bob_dir.join("xlib"),
        },
    ) else {
        return Vec::new();
    };
    index
        .rows
        .into_iter()
        .filter_map(|row| {
            protocol::candidate_line(
                OsStr::new(&row.path),
                &row.title,
                "reference notes",
                false,
            )
        })
        .collect()
}

/// Gap Note phrases in the Log Recall frecency order.
fn gap_phrases(bob_dir: &Path) -> Vec<String> {
    let Ok(catalog) = crate::native::log_history::load_read_only(
        bob_dir,
        Some(Duration::from_secs(30)),
    ) else {
        return Vec::new();
    };
    crate::native::log_history::rank_phrases(
        &catalog,
        crate::native::log_history::LogKind::Gap,
        None,
    )
    .into_iter()
    .filter_map(|row| {
        protocol::candidate_line(
            OsStr::new(&row.phrase.text),
            &format!("{} uses · {}", row.phrase.uses, row.phrase.last_used),
            "Gap Notes",
            false,
        )
    })
    .collect()
}

/// Root album stems for `bob albums update`. Read-only scan of the album
/// registry; config-only kinds are never offered.
fn album_stems(bob_dir: &Path) -> Vec<String> {
    let registry =
        crate::native::albums::registry::AlbumRegistry::discover_read_only(
            bob_dir,
        );
    let mut stems = registry
        .albums
        .iter()
        .map(|entry| entry.declaration.stem.clone())
        .collect::<Vec<_>>();
    stems.sort();
    stems.dedup();
    stems
        .into_iter()
        .filter_map(|stem| {
            protocol::candidate_line(
                OsStr::new(&stem),
                "album",
                "album stems",
                false,
            )
        })
        .collect()
}

/// Areas and projects that can own a new album, as extensionless
/// vault-relative paths. The configured vault root is always offered for a
/// root album even when its file is missing; create still refuses a missing
/// vault root. Read-only scan; never broadens the task-route provider.
fn album_parents(bob_dir: &Path) -> Vec<String> {
    let snapshot =
        crate::native::notebooks::snapshot::VaultSnapshot::load_read_only(
            bob_dir,
        );
    let mut lines = Vec::new();
    if let Some(line) = protocol::candidate_line(
        OsStr::new(crate::native::vault_root::stem()),
        "vault root (root album)",
        "album parents",
        false,
    ) {
        lines.push(line);
    }
    let mut areas = Vec::new();
    let mut projects = Vec::new();
    for (path, file) in &snapshot.files {
        let slashed = path.to_string_lossy().replace('\\', "/");
        if crate::native::vault_root::is_vault_root_path(&slashed) {
            continue;
        }
        let relative = slashed
            .strip_suffix(".md")
            .or_else(|| slashed.strip_suffix(".MD"))
            .unwrap_or(&slashed)
            .to_owned();
        match file.lite.kind {
            crate::native::notebooks::snapshot::LiteKind::Area => areas.push((
                relative,
                "area".to_string(),
                "album parents".to_string(),
            )),
            crate::native::notebooks::snapshot::LiteKind::Project {
                ..
            } => projects.push((
                relative,
                "project".to_string(),
                "album parents".to_string(),
            )),
            _ => {}
        }
    }
    areas.sort();
    projects.sort();
    lines.extend(areas.into_iter().chain(projects).filter_map(
        |(relative, description, group)| {
            protocol::candidate_line(
                OsStr::new(&relative),
                &description,
                &group,
                false,
            )
        },
    ));
    lines
}

fn record_types(context: &Context) -> Vec<String> {
    let records = record_context(context);
    // Incomplete discovery hides every record type, matching
    // `append_record_targets`: a partial registry must not offer routes.
    if !matches!(
        &records.registry().health,
        crate::native::albums::registry::DiscoveryHealth::Complete
    ) {
        return Vec::new();
    }
    let mut kinds = records.usable_kinds();
    kinds.sort_by(|left, right| {
        left.record_type()
            .dir
            .cmp(&right.record_type().dir)
            .then_with(|| left.record_type().id.cmp(&right.record_type().id))
    });
    kinds
        .iter()
        .filter_map(|kind| {
            let record_type = kind.record_type();
            protocol::candidate_line(
                OsStr::new(&record_type.id),
                &format!("{} · {}/", record_type.label, record_type.dir),
                "record types",
                false,
            )
        })
        .collect()
}

/// Existing stems in the retained `TYPE` folder, in index order. An
/// absent `TYPE` offers a hint instead of scanning; an invalid `TYPE`
/// offers nothing so no unrelated folder is scanned.
fn record_stems(context: &Context) -> Vec<String> {
    let Some(record_type_id) = context.record_type.as_deref() else {
        return vec![protocol::message_line(MISSING_RECORD_TYPE_MESSAGE)];
    };
    let Some(record_type) = resolved_record_type(context, record_type_id)
    else {
        return Vec::new();
    };
    let mut catalog =
        crate::native::records::RecordCatalog::new(&context.bob_dir);
    let folder = catalog.folder(&record_type.dir).clone();
    let group = format!("stems in {}", record_type.id);
    folder
        .notes()
        .iter()
        .filter_map(|note| {
            let description = note.title.clone().unwrap_or_default();
            protocol::candidate_line(
                OsStr::new(&note.stem),
                &description,
                &group,
                false,
            )
        })
        .collect()
}

/// `KEY=VALUE` edits for the retained `TYPE`: schema keys as `KEY=`,
/// then allowed choices, dynamic dates, and catalog suggestions as
/// `KEY=value`. Reuses the same record catalogs as capture. An absent
/// `TYPE` offers a hint; an invalid `TYPE` offers nothing.
fn record_sets(context: &Context) -> Vec<String> {
    let Some(record_type_id) = context.record_type.as_deref() else {
        return vec![protocol::message_line(MISSING_RECORD_TYPE_MESSAGE)];
    };
    let Some(record_type) = resolved_record_type(context, record_type_id)
    else {
        return Vec::new();
    };
    let mut catalog =
        crate::native::records::RecordCatalog::new(&context.bob_dir);
    let folder = catalog.folder(&record_type.dir).clone();
    let mut lines = Vec::new();
    for field in &record_type.fields {
        let mut field_detail =
            format!("{} · {}", field.label, field.kind.kind_name());
        if let Some(description) =
            effective_description(field.description.as_deref())
        {
            field_detail.push_str(" — ");
            field_detail.push_str(description);
        }
        let key_line = protocol::candidate_line(
            OsStr::new(&format!("{}=", field.key)),
            &field_detail,
            "record fields",
            true,
        );
        if let Some(line) = key_line {
            lines.push(line);
        }
        match &field.kind {
            crate::native::records::FieldKind::Choices(choices) => {
                for choice in choices {
                    let description =
                        effective_description(choice.description.as_deref())
                            .map(|description| {
                                format!("{} — {description}", choice.label)
                            })
                            .unwrap_or_else(|| choice.label.clone());
                    if let Some(line) = protocol::candidate_line(
                        OsStr::new(&format!("{}={}", field.key, choice.value)),
                        &description,
                        "record values",
                        true,
                    ) {
                        lines.push(line);
                    }
                }
            }
            crate::native::records::FieldKind::Date => {
                for value in ["today", "yesterday"] {
                    if let Some(line) = protocol::candidate_line(
                        OsStr::new(&format!("{}={value}", field.key)),
                        value,
                        "record values",
                        true,
                    ) {
                        lines.push(line);
                    }
                }
            }
            crate::native::records::FieldKind::Area
            | crate::native::records::FieldKind::Root => {
                let lookup = crate::native::records::area::AreaLookup::load(
                    &context.bob_dir,
                );
                for row in lookup.completion_candidates(&field.kind) {
                    let description = row
                        .description
                        .as_deref()
                        .unwrap_or(row.display.as_str());
                    if let Some(line) = protocol::candidate_line(
                        OsStr::new(&format!("{}={}", field.key, row.insert)),
                        description,
                        "record values",
                        true,
                    ) {
                        lines.push(line);
                    }
                }
            }
            _ => {}
        }
        if field.suggest {
            for suggestion in folder.value_suggestions(&field.key) {
                if let Some(line) = protocol::candidate_line(
                    OsStr::new(&format!("{}={}", field.key, suggestion.insert)),
                    &suggestion.display(),
                    "record values",
                    true,
                ) {
                    lines.push(line);
                }
            }
        }
    }
    lines
}

fn record_context(
    context: &Context,
) -> crate::native::records::context::RecordContext {
    crate::native::records::context::RecordContext::discover_read_only(
        &context.bob_dir,
    )
}

/// Record completion accepts either the schema noun or its album/folder
/// stem, and never picks a winner from an incomplete or conflicting registry.
/// A healthy selected album still resolves when unrelated vault discovery is
/// partial; the full type list stays gated on complete discovery.
fn resolved_record_type(
    context: &Context,
    selector: &str,
) -> Option<crate::native::records::RecordType> {
    let records = record_context(context);
    match records.resolve(selector) {
        crate::native::records::context::RecordKindResolution::Valid {
            kind,
            ..
        } => Some(kind.record_type().clone()),
        _ => None,
    }
}

/// Remembered task types, including hidden names so hide, unhide,
/// color, and rename can all operate on the existing catalog. This uses
/// the completion-only catalog load and performs no vault writes.
fn theme_names(context: &Context) -> Vec<String> {
    let today = crate::native::env::current_datetime().date();
    let Ok(catalog) =
        crate::native::pomodoro_themes::Catalog::load_for_completion(
            &context.bob_dir,
            today,
            Default::default(),
            None,
        )
    else {
        return Vec::new();
    };
    let mut names: Vec<String> = catalog
        .records()
        .filter_map(|record| {
            protocol::candidate_line(
                OsStr::new(&record.name),
                "remembered type",
                "types",
                false,
            )
        })
        .collect();
    if let Some(entries) = catalog.configured_themes() {
        let known: std::collections::BTreeSet<&str> = catalog
            .records()
            .map(|record| record.key.as_str())
            .collect();
        for entry in entries {
            if known.contains(entry.key.as_str()) {
                continue;
            }
            if let Some(line) = protocol::candidate_line(
                OsStr::new(&entry.name),
                "configured type",
                "types",
                false,
            ) {
                names.push(line);
            }
        }
    }
    names
}

/// Relation labels, including hidden labels so rename can recover a label
/// that is no longer suggested by the default list. Configured cancel
/// labels note their consequence (`N links · cancels source` / `N links ·
/// completes source` / `N links · moves dependents`), and the label's
/// sentence comes last.
fn relation_labels(context: &Context, include_hidden: bool) -> Vec<String> {
    let Ok(catalog) =
        crate::native::relation_labels::Catalog::load(&context.bob_dir)
    else {
        return Vec::new();
    };
    let policy = crate::native::config::load_relations_config(
        &crate::native::config::config_path(),
    )
    .unwrap_or_default();
    catalog
        .records()
        .filter(|record| {
            !crate::native::task_relations::is_chain_label(&record.key)
        })
        .filter_map(|record| {
            let hidden = catalog.is_hidden(&record.key);
            if hidden && !include_hidden {
                return None;
            }
            let mut description = format!(
                "{} link{}",
                record.count,
                if record.count == 1 { "" } else { "s" },
            );
            if policy.is_cancel_label(&record.key) {
                description.push_str(" · cancels source");
            }
            if policy.is_complete_label(&record.key) {
                description.push_str(" · completes source");
            }
            if policy.moves_dependents(&record.key) {
                description.push_str(" · moves dependents");
            }
            if hidden {
                description.push_str(" · hidden");
            }
            if let Some(meaning) = catalog.description(&record.key) {
                description.push_str(" · ");
                description.push_str(meaning);
            }
            protocol::candidate_line(
                OsStr::new(&record.name),
                &description,
                "relation labels",
                false,
            )
        })
        .collect()
}

/// Routes in capture-targets scan order: the default inbox, then
/// areas, then projects. Groups `inbox` / `areas` / `projects`. This stays
/// on the task-only scan so shell `--route` completion never offers
/// notebooks as task homes; route completion owns the notebook rows.
fn routes(bob_dir: &Path) -> Vec<String> {
    let report = capture_targets::scan_capture_targets_for_completion(bob_dir);
    let mut lines = Vec::with_capacity(report.targets.len());
    for target in &report.targets {
        let (group, description) = match target.kind {
            capture_targets::CaptureTargetKind::Inbox => {
                ("inbox", "inbox · default capture target".to_string())
            }
            capture_targets::CaptureTargetKind::Area => {
                ("areas", "area".to_string())
            }
            capture_targets::CaptureTargetKind::Project => (
                "projects",
                target
                    .status
                    .as_deref()
                    .map(|status| format!("project · {status}"))
                    .unwrap_or_else(|| "project".to_string()),
            ),
            capture_targets::CaptureTargetKind::Record => (
                "records",
                format!(
                    "{} · {} {}",
                    target.record_type.as_deref().unwrap_or("record"),
                    target.count.unwrap_or(0),
                    if target.count == Some(1) {
                        "note"
                    } else {
                        "notes"
                    },
                ),
            ),
            capture_targets::CaptureTargetKind::Notebook => {
                // Unreachable on the task-only scan; keep the match
                // exhaustive without offering a notebook task home.
                continue;
            }
        };
        if let Some(line) = protocol::candidate_line(
            OsStr::new(&target.route),
            &description,
            group,
            false,
        ) {
            lines.push(line);
        }
    }
    lines
}

/// Non-Tasks sections of the routed note, in document order under
/// `sections in <route>`. A missing note is not an error: it offers
/// nothing so picker callers skip the chooser.
fn sections(context: &Context) -> Vec<String> {
    let Some(route) = context.route.as_deref() else {
        return vec![protocol::message_line(MISSING_ROUTE_MESSAGE)];
    };
    let contents = match fs::read_to_string(
        context.bob_dir.join(capture::route_label(route)),
    ) {
        Ok(contents) => contents,
        Err(_) => return Vec::new(),
    };
    let group = format!("sections in {route}");
    capture::non_tasks_section_headings(&contents)
        .iter()
        .filter_map(|heading| {
            protocol::candidate_line(
                OsStr::new(&heading.title),
                &format!("H{}", heading.level),
                &group,
                false,
            )
        })
        .collect()
}

/// Open tasks of the routed note, in scanner order under
/// `tasks in <route>`. The value is the block ID exactly as the
/// flag expects it; tasks without one are skipped because the flag
/// cannot name them.
fn tasks(context: &Context) -> Vec<String> {
    let Some(route) = context.route.as_deref() else {
        return vec![protocol::message_line(MISSING_ROUTE_MESSAGE)];
    };
    let group = format!("tasks in {route}");
    open_tasks(context, route)
        .into_iter()
        .filter_map(|task| {
            protocol::candidate_line(
                OsStr::new(task.block_id.as_deref()?),
                &task.description,
                &group,
                false,
            )
        })
        .collect()
}

fn open_tasks(context: &Context, route: &str) -> Vec<note_tasks::NoteTask> {
    let contents = match fs::read_to_string(
        context.bob_dir.join(capture::route_label(route)),
    ) {
        Ok(contents) => contents,
        Err(_) => return Vec::new(),
    };
    let settings = note_tasks::read_settings(&context.bob_dir);
    let idea_note = idea_notes::idea_note_on_disk(
        &context.bob_dir,
        Path::new(&capture::route_label(route)),
        &contents,
    );
    std::iter::once(contents)
        .chain(idea_note.map(|(_, contents)| contents))
        .flat_map(|contents| {
            note_tasks::scan(&contents, &settings)
                .open_tasks()
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Child drawers of the `--task` parent, in document order under
/// `drawers`. The value is the exact TITLE the flag expects.
fn drawers(context: &Context) -> Vec<String> {
    let Some(route) = context.route.as_deref() else {
        return vec![protocol::message_line(MISSING_ROUTE_MESSAGE)];
    };
    let Some(task) = context.task.as_deref() else {
        return vec![protocol::message_line(MISSING_TASK_MESSAGE)];
    };
    let contents = match fs::read_to_string(
        context.bob_dir.join(capture::route_label(route)),
    ) {
        Ok(contents) => contents,
        Err(_) => return Vec::new(),
    };
    let settings = note_tasks::read_settings(&context.bob_dir);
    let Ok(contents) = idea_notes::contents_with_task(
        &context.bob_dir,
        Path::new(&capture::route_label(route)),
        contents,
        task,
        &settings,
    ) else {
        return Vec::new();
    };
    let scan = note_tasks::scan(&contents, &settings);
    let note_tasks::BlockIdLookup::Found(parent) = scan.by_block_id(task)
    else {
        return Vec::new();
    };
    capture_drawers::drawers(&contents, parent)
        .iter()
        .filter_map(|section| {
            let description = match section.entry_count {
                0 => String::new(),
                1 => "1 item".to_string(),
                count => format!("{count} items"),
            };
            protocol::candidate_line(
                OsStr::new(&section.title),
                &description,
                "drawers",
                false,
            )
        })
        .collect()
}

/// Open Pomodoros from today's daily note under `open Pomodoros`.
/// The value is the stale-safe ref the flag expects; the description
/// pairs the time range with the name.
fn pomodoros(context: &Context) -> Vec<String> {
    let day_file = pomodoro::day_file_for(&context.bob_dir);
    let contents = match fs::read_to_string(&day_file) {
        Ok(contents) => contents,
        Err(_) => return Vec::new(),
    };
    capture_pomodoros::scan(&contents)
        .entries
        .iter()
        .filter(|entry| entry.state == capture_pomodoros::PomodoroState::Open)
        .filter_map(|entry| {
            let description = match (&entry.time_range, &entry.name) {
                (Some(time), Some(name)) => format!("{time} · {name}"),
                (Some(time), None) => format!("{time} · open"),
                (None, Some(name)) => name.clone(),
                (None, None) => "open".to_string(),
            };
            protocol::candidate_line(
                OsStr::new(&entry.pomodoro_ref.to_string()),
                &description,
                "open Pomodoros",
                false,
            )
        })
        .collect()
}

/// Plugin IDs from the repo checkout: directory names under
/// `<repo>/plugins/*/`, sorted. Never git: this is a directory read.
fn plugins(context: &Context) -> Vec<String> {
    let Some(repo) = context.repo.as_deref() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(repo.join("plugins")) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && let Some(name) = entry.file_name().to_str().map(str::to_string)
        {
            names.push(name);
        }
    }
    names.sort();
    names
        .iter()
        .filter_map(|name| {
            protocol::candidate_line(OsStr::new(name), "", "plugins", false)
        })
        .collect()
}

/// Live metric ids from the stats registry. Hidden ids stay completable
/// so `bob stats show` can name them explicitly.
fn metrics() -> Vec<String> {
    let config = match config::load_stats_config(&config::config_path()) {
        Ok(config) => config,
        Err(_) => return Vec::new(),
    };
    let registry = crate::native::stats::build_registry(&config);
    registry
        .defs
        .iter()
        .filter_map(|def| {
            let group = if registry.is_hidden(&def.id) {
                "hidden"
            } else {
                "metrics"
            };
            protocol::candidate_line(
                OsStr::new(&def.id),
                def.kind_name(),
                group,
                false,
            )
        })
        .collect()
}

/// Configured `randomize` priority labels in config order; the
/// description is the roll window. A missing config offers nothing.
fn levels() -> Vec<String> {
    let property = match config::load_priority_property(&config::config_path())
    {
        Ok(property) => property,
        Err(_) => return Vec::new(),
    };
    property
        .levels()
        .iter()
        .filter_map(|level| {
            protocol::candidate_line(
                OsStr::new(level.label()),
                &format!("{}–{} days", level.min_days(), level.max_days()),
                "label",
                false,
            )
        })
        .collect()
}

/// Task templates in config order, each with its name.
fn task_templates() -> Vec<String> {
    let path = config::config_path();
    let Ok(config) = config::load_task_templates_config(&path) else {
        return Vec::new();
    };
    config
        .templates
        .iter()
        .filter_map(|template| {
            protocol::candidate_line(
                OsStr::new(&template.id),
                &template.name,
                "task templates",
                false,
            )
        })
        .collect()
}

/// Vault notes complete as paths relative to the vault root.
fn vault_notes(context: &Context) -> Vec<String> {
    vec![protocol::files_in_line(
        &context.bob_dir.display().to_string(),
        "*.md",
    )]
}

/// Prose notes complete by their vault-relative stem and expose the
/// current section count in the candidate description.
fn prose_notes(context: &Context) -> Vec<String> {
    crate::native::prose::completion_candidates(&context.bob_dir)
        .iter()
        .filter_map(|(path, description)| {
            protocol::candidate_line(
                OsStr::new(path),
                description,
                "prose",
                false,
            )
        })
        .collect()
}

/// Snapshot ids and ordinal aliases from the read-only prose history.
fn prose_snapshot_versions(bob_dir: &Path) -> Vec<String> {
    let Ok(histories) = crate::native::prose::snapshots::histories(bob_dir)
    else {
        return Vec::new();
    };
    let mut candidates = BTreeMap::new();
    candidates.insert("latest".to_string(), "latest version".to_string());
    for history in histories {
        for version in history.versions {
            candidates.insert(
                version.id.clone(),
                format!("{} · v{}", history.note, version.ordinal),
            );
            let ordinal = format!("v{}", version.ordinal);
            candidates
                .entry(ordinal)
                .or_insert_with(|| format!("version {}", version.ordinal));
        }
    }
    candidates
        .into_iter()
        .filter_map(|(value, help)| {
            protocol::candidate_line(
                OsStr::new(&value),
                &help,
                "snapshot versions",
                false,
            )
        })
        .collect()
}

/// Version ids and ordinal aliases from every `bob snapshots` history.
/// `text not kept` rows have no bytes to show, so they are left out.
fn snapshot_versions(bob_dir: &Path) -> Vec<String> {
    let Ok(histories) = crate::native::snapshots::history::all(bob_dir) else {
        return Vec::new();
    };
    let mut candidates = BTreeMap::new();
    candidates.insert("latest".to_string(), "latest kept version".to_string());
    for history in histories {
        for version in history.versions.iter().filter(|row| row.is_version()) {
            candidates.insert(
                version.id.clone(),
                format!("{} · v{}", history.subject, version.ordinal),
            );
            candidates
                .entry(format!("v{}", version.ordinal))
                .or_insert_with(|| format!("version {}", version.ordinal));
        }
    }
    candidates
        .into_iter()
        .filter_map(|(value, help)| {
            protocol::candidate_line(
                OsStr::new(&value),
                &help,
                "snapshot versions",
                false,
            )
        })
        .collect()
}

/// Computed album roots for `bob albums list -r`. Read-only scan;
/// never broadens the task-route provider.
fn album_roots(bob_dir: &Path) -> Vec<String> {
    let registry =
        crate::native::albums::registry::AlbumRegistry::discover_read_only(
            bob_dir,
        );
    let mut roots = registry
        .albums
        .iter()
        .filter_map(|entry| entry.root.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    roots.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    roots
        .into_iter()
        .filter_map(|root| {
            protocol::candidate_line(
                OsStr::new(&root),
                &format!("albums in {root}"),
                "album roots",
                false,
            )
        })
        .collect()
}

/// Every open root, in root order, as the note name a person types.
fn root_notes(bob_dir: &Path) -> Vec<String> {
    let lookup = crate::native::records::area::AreaLookup::load(bob_dir);
    lookup
        .completion_candidates(&crate::native::records::FieldKind::Root)
        .into_iter()
        .filter_map(|row| {
            let help =
                match row.detail.as_deref().or(row.description.as_deref()) {
                    Some(text) => format!("{} · {text}", row.display),
                    None => row.display.clone(),
                };
            protocol::candidate_line(
                OsStr::new(row.insert.trim_matches(['[', ']'])),
                &help,
                "roots",
                false,
            )
        })
        .collect()
}

/// Live non-inbox area notes for `bob albums list -a`. Read-only scan;
/// top-level life areas first, then non-inbox nested sub-areas.
fn area_notes(bob_dir: &Path) -> Vec<String> {
    let lookup = crate::native::records::area::AreaLookup::load(bob_dir);
    let mut lines = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in crate::native::records::area::completion_candidates(
        &lookup.snapshot,
        &lookup.graph,
    ) {
        seen.insert(row.path.clone());
        let value = row
            .insert
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
            .unwrap_or(&row.stem);
        let description =
            match (row.detail.as_deref(), row.description.as_deref()) {
                (Some(detail), Some(summary)) => {
                    format!("{detail} — {summary}")
                }
                (Some(detail), None) => detail.to_owned(),
                (None, Some(summary)) => summary.to_owned(),
                (None, None) => row.display.clone(),
            };
        if let Some(line) = protocol::candidate_line(
            OsStr::new(value),
            &description,
            "areas",
            false,
        ) {
            lines.push(line);
        }
    }
    for node in crate::native::records::area::area_outline_preorder(
        &lookup.snapshot,
        &lookup.graph,
    ) {
        if seen.contains(&node.path) {
            continue;
        }
        let description =
            node.summary.as_deref().unwrap_or(node.title.as_str());
        if let Some(line) = protocol::candidate_line(
            OsStr::new(&node.link),
            description,
            "areas",
            false,
        ) {
            lines.push(line);
        }
    }
    lines
}

/// Computed notebook roots for `bob notebooks list -r`. Read-only scan;
/// never broadens the task-route provider.
fn notebook_roots(bob_dir: &Path) -> Vec<String> {
    let snapshot =
        crate::native::notebooks::snapshot::VaultSnapshot::load_read_only(
            bob_dir,
        );
    let analysis = crate::native::notebooks::scan::analyze(&snapshot);
    let mut roots = analysis
        .report
        .notebooks
        .iter()
        .filter_map(|entry| entry.root.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    roots.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    roots
        .into_iter()
        .filter_map(|root| {
            protocol::candidate_line(
                OsStr::new(&root),
                &format!("notebooks in {root}"),
                "notebook roots",
                false,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_value_completion_shows_choice_description_in_zsh_column() {
        let temp = tempfile::tempdir().expect("temp vault");
        std::fs::write(
            temp.path().join("body.md"),
            "---\ntype: \"[[area]]\"\n---\n# Body\n",
        )
        .expect("write root note");
        std::fs::create_dir_all(temp.path().join("eat")).expect("album dir");
        std::fs::write(
            temp.path().join("eat.md"),
            r#"---
type: "[[album]]"
parent: "[[body]]"
summary: Places to eat.
emoji: "🍽️"
record:
  noun: meal
  label: Meal
  fields:
    category:
      label: Category
      description: Choose what we go there for; cuisine beats format.
      values:
        coffee:
          label: Coffee
          description: Drinks and sweets.
        dinner: Dinner
    location: {}
---
# Eat
"#,
        )
        .expect("write album");
        let context = Context {
            path: vec!["records".to_owned()],
            bob_dir: temp.path().to_path_buf(),
            route: None,
            task: None,
            repo: None,
            ref_dir: None,
            record_type: Some("meal".to_owned()),
        };
        let lines = record_sets(&context);
        assert!(
            lines.iter().any(|line| {
                line.starts_with(
                    "category=\tCategory · choices — Choose what we go there for; cuisine beats format.\t",
                )
            }),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("location=\tLocation · text\t")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.starts_with(
                    "category=coffee\tCoffee — Drinks and sweets.\t",
                )
            }),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| { line.starts_with("category=dinner\tDinner\t") }),
            "{lines:?}"
        );
    }

    #[test]
    fn record_value_completion_hides_invalid_descriptions_in_zsh_column() {
        let temp = tempfile::tempdir().expect("temp vault");
        std::fs::write(
            temp.path().join("body.md"),
            "---\ntype: \"[[area]]\"\n---\n# Body\n",
        )
        .expect("write root note");
        std::fs::create_dir_all(temp.path().join("eat")).expect("album dir");
        std::fs::write(
            temp.path().join("eat.md"),
            r#"---
type: "[[album]]"
parent: "[[body]]"
summary: Places to eat.
emoji: "🍽️"
record:
  noun: meal
  label: Meal
  fields:
    category:
      label: Category
      description: 7
      values:
        coffee:
          label: Coffee
          description: 42
        dinner: Dinner
---
# Eat
"#,
        )
        .expect("write album");
        let context = Context {
            path: vec!["records".to_owned()],
            bob_dir: temp.path().to_path_buf(),
            route: None,
            task: None,
            repo: None,
            ref_dir: None,
            record_type: Some("meal".to_owned()),
        };
        let lines = record_sets(&context);
        let text = lines.join("\n");
        assert!(!text.contains('\0'), "NUL sentinel leaks: {text}");
        assert!(!text.contains("\\u0000"), "escaped NUL leaks: {text}");
        assert!(
            lines.iter().any(|line| {
                line.starts_with("category=\tCategory · choices\t")
            }),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|line| {
                line.starts_with("category=")
                    && line.contains(" — ")
                    && !line.starts_with("category=dinner")
            }),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| { line.starts_with("category=coffee\tCoffee\t") }),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|line| {
                line.starts_with("category=coffee\tCoffee — ")
            }),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| { line.starts_with("category=dinner\tDinner\t") }),
            "{lines:?}"
        );
    }
}
