//! Pure task-theme suggestion resolver over a [`HomeSource`].

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use super::{Catalog, ThemeRef};
use crate::native::{
    collect_done::trailing_block_id_in_line,
    config::PlanConfig,
    plan_budget::normalize_component,
    pomodoro_homes::{HomeResolver, HomeSource, Hue, NoteKind, NoteTheme},
    ref_tasks::{has_ref_token, strip_blockquote_prefix, task_mark},
    task_status_hooks::canonical_daily_date,
    task_theme::{parse_task_theme, RepairKind, TaskThemeState},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SuggestionSource {
    Task,
    Reading,
    Note,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NoteOrigin {
    pub(crate) path: String,
    pub(crate) stem: String,
    pub(crate) kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hue: Option<Hue>,
    pub(crate) chain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ThemeSuggestion {
    pub(crate) theme: ThemeRef,
    pub(crate) source: SuggestionSource,
    pub(crate) label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) from: Option<NoteOrigin>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_inherited"
    )]
    pub(crate) inherited: Option<Option<Box<ThemeSuggestion>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) repair: Option<RepairKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SuggestWarning {
    pub(crate) code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SuggestResult {
    pub(crate) suggestion: Option<ThemeSuggestion>,
    pub(crate) warnings: Vec<SuggestWarning>,
}

fn serialize_inherited<S>(
    value: &Option<Option<Box<ThemeSuggestion>>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match value {
        None => serializer.serialize_none(),
        Some(None) => serializer.serialize_none(),
        Some(Some(inner)) => inner.serialize(serializer),
    }
}

pub(crate) fn suggest_for_task<S: HomeSource>(
    source: &mut HomeResolver<S>,
    catalog: &Catalog,
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
) -> SuggestResult {
    if is_closed_task(line) {
        return SuggestResult {
            suggestion: None,
            warnings: vec![SuggestWarning {
                code: "closed_task".to_string(),
                path: None,
            }],
        };
    }
    let field = parse_task_theme(line);
    let inherited =
        resolve_without_task_field(source, catalog, cfg, residence_path, line);
    match field {
        TaskThemeState::Set { value, key } => {
            let name = catalog.display_name(&key, &value);
            SuggestResult {
                suggestion: Some(ThemeSuggestion {
                    theme: catalog.theme_ref(&key, &name),
                    source: SuggestionSource::Task,
                    label: "this task".to_string(),
                    from: None,
                    inherited: Some(inherited.suggestion.map(|suggestion| {
                        Box::new(without_inherited(suggestion))
                    })),
                    repair: None,
                }),
                warnings: inherited.warnings,
            }
        }
        TaskThemeState::Repair { kind } => {
            let mut result = inherited;
            if let Some(suggestion) = result.suggestion.as_mut() {
                suggestion.repair = Some(kind);
            }
            result
        }
        TaskThemeState::None => inherited,
    }
}

/// As-if-open typing for closed tasks: the same rule as
/// [`suggest_for_task`] without the `closed_task` refusal. The close already
/// reads pre-close types for the same reason, and agreement types worked
/// links as if their tasks were open.
#[allow(dead_code)]
pub(crate) fn suggest_for_task_as_if_open<S: HomeSource>(
    source: &mut HomeResolver<S>,
    catalog: &Catalog,
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
) -> SuggestResult {
    let field = parse_task_theme(line);
    let inherited =
        resolve_without_task_field(source, catalog, cfg, residence_path, line);
    match field {
        TaskThemeState::Set { value, key } => {
            let name = catalog.display_name(&key, &value);
            SuggestResult {
                suggestion: Some(ThemeSuggestion {
                    theme: catalog.theme_ref(&key, &name),
                    source: SuggestionSource::Task,
                    label: "this task".to_string(),
                    from: None,
                    inherited: Some(inherited.suggestion.map(|suggestion| {
                        Box::new(without_inherited(suggestion))
                    })),
                    repair: None,
                }),
                warnings: inherited.warnings,
            }
        }
        TaskThemeState::Repair { kind } => {
            let mut result = inherited;
            if let Some(suggestion) = result.suggestion.as_mut() {
                suggestion.repair = Some(kind);
            }
            result
        }
        TaskThemeState::None => inherited,
    }
}

pub(crate) fn suggest_for_new_task<S: HomeSource>(
    source: &mut HomeResolver<S>,
    catalog: &Catalog,
    cfg: &PlanConfig,
    residence_path: &Path,
) -> SuggestResult {
    with_global_default(
        note_default(source, catalog, residence_path, false),
        catalog,
        cfg,
    )
}

fn resolve_without_task_field<S: HomeSource>(
    source: &mut HomeResolver<S>,
    catalog: &Catalog,
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
) -> SuggestResult {
    if is_reading_task(line)
        && let Some(name) = cfg.reading_theme()
    {
        let key = normalize_component(name);
        let display = catalog.display_name(&key, name);
        return SuggestResult {
            suggestion: Some(ThemeSuggestion {
                theme: catalog.theme_ref(&key, &display),
                source: SuggestionSource::Reading,
                label: "reading task".to_string(),
                from: None,
                inherited: None,
                repair: None,
            }),
            warnings: Vec::new(),
        };
    }
    if let Some(root_path) = source.root_walk_start(residence_path, line) {
        return with_global_default(
            note_default(source, catalog, &root_path, true),
            catalog,
            cfg,
        );
    }
    with_global_default(
        note_default(source, catalog, residence_path, false),
        catalog,
        cfg,
    )
}

/// Catalog-free effective type key: the task field (closed rows
/// included; repair states fall through), then the reading rule, then
/// the nearest `task_type:`/`theme:` default on the task's own walk
/// (`task_type: off` stops note inheritance), then the global default.
/// Never consults the `types:` catalog, so unconfigured types still
/// match. Shared by the type pill and the clock so they cannot drift.
pub(crate) fn effective_type_key<S: HomeSource>(
    source: &mut HomeResolver<S>,
    reading: Option<&str>,
    default: Option<&str>,
    residence_path: &Path,
    line: &str,
) -> Option<String> {
    if let TaskThemeState::Set { key, .. } = parse_task_theme(line) {
        return Some(key);
    }
    if is_reading_task(line)
        && let Some(name) = reading
    {
        return Some(normalize_component(name));
    }
    let root_start = source.root_walk_start(residence_path, line);
    let (start, from_root) = match root_start {
        Some(path) => (path, true),
        None => (residence_path.to_path_buf(), false),
    };
    if let Some(key) = note_key_walk(source, &start, from_root) {
        return Some(key);
    }
    default.map(normalize_component)
}

/// [`effective_type_key`], and the name for a Pomodoro of that type: as the
/// task spells it, else the key in capitals. This is how a wake and an agent
/// link are placed (`docs/agents.md` § Today links).
pub(crate) fn effective_type<S: HomeSource>(
    source: &mut HomeResolver<S>,
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
) -> Option<(String, String)> {
    let key = effective_type_key(
        source,
        cfg.reading_theme(),
        cfg.default_type(),
        residence_path,
        line,
    )?;
    let name = match parse_task_theme(line) {
        TaskThemeState::Set { value, .. } => value,
        _ => key.to_ascii_uppercase(),
    };
    Some((key, name))
}

/// Catalog-free note-default walk: the normalized key of the nearest
/// `task_type:`/`theme:` name on the walk, or `None` when `off` stops
/// inheritance, no name is found, or a daily residence has no root.
/// Shared by [`note_default`] and [`effective_type_key`].
fn note_key_walk<S: HomeSource>(
    source: &mut HomeResolver<S>,
    residence_path: &Path,
    from_root_field: bool,
) -> Option<String> {
    let (_, hit, _) =
        note_key_walk_full(source, residence_path, from_root_field);
    hit.map(|hit| hit.key)
}

/// One shared-walk hit: the normalized key and its walk index.
struct NoteKeyHit {
    key: String,
    index: usize,
}

/// Full shared walk backing both the suggestion pill and the clock:
/// the residence chain, the nearest name hit (if any), and the
/// default warnings in walk order.
fn note_key_walk_full<S: HomeSource>(
    source: &mut HomeResolver<S>,
    residence_path: &Path,
    from_root_field: bool,
) -> (Vec<String>, Option<NoteKeyHit>, Vec<SuggestWarning>) {
    if !from_root_field && canonical_daily_date(residence_path).is_some() {
        return (Vec::new(), None, Vec::new());
    }
    let home = source.resolve_note(residence_path);
    let mut warnings = Vec::new();
    let mut seen_invalid = BTreeSet::new();
    let mut seen_conflict = BTreeSet::new();
    let mut hit: Option<NoteKeyHit> = None;
    for (index, path_str) in home.residence_chain.iter().enumerate() {
        let path = Path::new(path_str);
        let Some(facts) = source.facts(path) else {
            continue;
        };
        if !matches!(facts.kind, NoteKind::Area | NoteKind::Project) {
            continue;
        }
        if facts.theme_conflict && seen_conflict.insert(path_str.clone()) {
            warnings.push(SuggestWarning {
                code: "type_default_conflict".to_string(),
                path: Some(path_str.clone()),
            });
        }
        match &facts.theme {
            None => {}
            Some(NoteTheme::Off) => {
                // `off` stops inheritance; a later name never wins.
                break;
            }
            Some(NoteTheme::Invalid(_))
                if seen_invalid.insert(path_str.clone()) =>
            {
                warnings.push(SuggestWarning {
                    code: "theme_default_invalid".to_string(),
                    path: Some(path_str.clone()),
                });
            }
            Some(NoteTheme::Invalid(_)) => {}
            Some(NoteTheme::Name(canonical)) => {
                hit = Some(NoteKeyHit {
                    key: normalize_component(canonical),
                    index,
                });
                break;
            }
        }
    }
    // The loop breaks on the first decisive note (`off` or a name) but
    // keeps invalid/conflict warnings from earlier notes only — matching
    // the historic single-pass order. Names after `off` are unreachable
    // because `off` breaks first.
    (home.residence_chain.clone(), hit, warnings)
}

fn with_global_default(
    mut result: SuggestResult,
    catalog: &Catalog,
    cfg: &PlanConfig,
) -> SuggestResult {
    if result.suggestion.is_none()
        && let Some(name) = cfg.default_type()
    {
        let key = normalize_component(name);
        let display = catalog.display_name(&key, name);
        result.suggestion = Some(ThemeSuggestion {
            theme: catalog.theme_ref(&key, &display),
            source: SuggestionSource::Default,
            label: "default type".to_string(),
            from: None,
            inherited: None,
            repair: None,
        });
    }
    result
}

fn note_default<S: HomeSource>(
    source: &mut HomeResolver<S>,
    catalog: &Catalog,
    residence_path: &Path,
    from_root_field: bool,
) -> SuggestResult {
    let (chain, hit, warnings) =
        note_key_walk_full(source, residence_path, from_root_field);
    let Some(hit) = hit else {
        return SuggestResult {
            suggestion: None,
            warnings,
        };
    };
    let (index, path_str) = (hit.index, chain[hit.index].clone());
    let key = hit.key;
    let path = Path::new(&path_str);
    let facts = source.facts(path).expect("note hit has facts");
    let canonical = match facts.theme {
        Some(NoteTheme::Name(canonical)) => canonical,
        _ => {
            return SuggestResult {
                suggestion: None,
                warnings,
            };
        }
    };
    let display = catalog.display_name(&key, &canonical);
    let declaring = source.resolve_note(path);
    let kind = match facts.kind {
        NoteKind::Area => "area",
        NoteKind::Project => "project",
        NoteKind::Other => unreachable!("filtered above"),
    };
    let stem = note_stem(path);
    SuggestResult {
        suggestion: Some(ThemeSuggestion {
            theme: catalog.theme_ref(&key, &display),
            source: SuggestionSource::Note,
            label: format!("from {stem}"),
            from: Some(NoteOrigin {
                path: path_str.clone(),
                stem,
                kind: kind.to_string(),
                hue: declaring.hue,
                chain: chain[..=index].to_vec(),
            }),
            inherited: None,
            repair: None,
        }),
        warnings,
    }
}

fn without_inherited(mut suggestion: ThemeSuggestion) -> ThemeSuggestion {
    suggestion.inherited = None;
    suggestion
}

fn is_closed_task(line: &str) -> bool {
    let stripped = strip_blockquote_prefix(line);
    matches!(task_mark(stripped), Some('x' | 'X' | '-'))
}

pub(crate) fn is_reading_task(line: &str) -> bool {
    if has_ref_token(line) {
        return true;
    }
    trailing_block_id_in_line(line).is_some_and(|id| {
        let lower = id.to_ascii_lowercase();
        lower == "ref" || lower.starts_with("ref-")
    })
}

fn note_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_lowercase()
}
