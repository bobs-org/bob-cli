//! Read-only evaluators for metrics derived from the shared vault index.
//!
//! Each evaluator is pure: all vault parsing and I/O happen in `index`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use chrono::NaiveDate;
use regex::Regex;

use super::{
    clock::StatsClock,
    homes::{split_from_homes, split_from_kept, HomesEngine},
    index::{
        canonical_daily_date, DailyNoteInputs, DateDiagnostic, DatedValue,
        IndexedTask, StatsIndex, TaskKindPart,
    },
    registry::{
        ChecklistMeasure, FieldSource, MetricDef, MetricSpec, MetricUnit,
        PomodoroMeasure, RecurringFilter, TaskEvent, TaskKindFilter,
    },
    report::StatsWarning,
    value::{ChecklistState, DailyValue, DataQuality},
};
use crate::native::{
    config::themes::{load_theme_sources, ThemeSources},
    pomodoro_homes::{split_minutes, Home, SessionKind},
    pomodoro_themes::routing::type_components,
    task_root::{parse_task_root, TaskRootState},
};

/// Evaluated daily facts for a single non-journal, non-formula metric.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetricEvaluation {
    /// Effective tracking start after explicit and global `since` rules.
    pub(crate) since: Option<NaiveDate>,
    pub(crate) values: Vec<DailyValue>,
    /// Metric-specific limitations that do not belong to one daily point.
    pub(crate) warnings: Vec<StatsWarning>,
}

/// Evaluate a Pomodoro, task, checklist, or field metric over the requested
/// dates. Journal and formula metrics are evaluated by their own phases.
pub(crate) fn evaluate_metric(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    global_since: Option<NaiveDate>,
) -> Option<MetricEvaluation> {
    let homes = HomesEngine::new(index);
    let sources = load_theme_sources();
    evaluate_with_homes(
        metric,
        index,
        dates,
        today,
        global_since,
        &homes,
        StatsClock::Worked,
        &sources,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_with_homes(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    global_since: Option<NaiveDate>,
    homes: &HomesEngine<'_>,
    clock: StatsClock,
    theme_sources: &ThemeSources,
) -> Option<MetricEvaluation> {
    let (inferred_since, evaluate, warnings) = match &metric.spec {
        MetricSpec::Pomodoro { .. } => {
            let since = pomodoro_inferred_since(index, clock);
            let values = if dates.is_empty() {
                Vec::new()
            } else {
                evaluate_pomodoros(
                    metric,
                    index,
                    dates,
                    today,
                    homes,
                    clock,
                    theme_sources,
                )
            };
            (since, values, Vec::new())
        }
        MetricSpec::Tasks { .. } => {
            let since = task_since(metric, index, homes);
            let effective_since = effective_since(metric, since, global_since);
            let values = if dates.is_empty() {
                Vec::new()
            } else {
                evaluate_tasks(
                    metric,
                    index,
                    dates,
                    today,
                    effective_since,
                    homes,
                )
            };
            (since, values, Vec::new())
        }
        MetricSpec::Checklist { .. } => {
            let inferred = checklist_since(metric, index, today);
            let since = effective_since(metric, inferred, global_since);
            if dates.is_empty() {
                (inferred, Vec::new(), Vec::new())
            } else {
                let result =
                    evaluate_checklist(metric, index, dates, today, since);
                (inferred, result.values, result.warnings)
            }
        }
        MetricSpec::Field { .. } => {
            let inferred = field_since(metric, index);
            let since = effective_since(metric, inferred, global_since);
            let values = if dates.is_empty() {
                Vec::new()
            } else {
                evaluate_fields(metric, index, dates, today, since)
            };
            (inferred, values, Vec::new())
        }
        MetricSpec::Formula { .. }
        | MetricSpec::Journal { .. }
        | MetricSpec::Span { .. } => {
            return None;
        }
    };

    // An explicit metric start replaces inferred history. The global start
    // is a floor applied after that choice. Off-clock and Total cannot start
    // before adoption; with no adoption every point stays not_tracked.
    let no_off_clock_tracking = metric.spec.is_pomodoro()
        && clock != StatsClock::Worked
        && inferred_since.is_none();
    let since = if metric.spec.is_pomodoro() && clock != StatsClock::Worked {
        pomodoro_effective_since(metric, inferred_since, global_since)
    } else {
        effective_since(metric, inferred_since, global_since)
    };
    let values = evaluate
        .into_iter()
        .map(|mut value| {
            if no_off_clock_tracking
                || since.is_some_and(|start| value.date < start)
            {
                value.value = None;
                value.num = None;
                value.den = None;
                value.quality = DataQuality::NotTracked;
                value.reason = Some("before tracking began".to_string());
                value.parts.clear();
                value.apportioned.clear();
                value.off_clock = None;
                value.off_clock_parts.clear();
                if value.checklist_state.is_some() {
                    value.checklist_state = Some(ChecklistState::NotTracked);
                }
            }
            value
        })
        .collect();

    Some(MetricEvaluation {
        since,
        values,
        warnings,
    })
}

pub(crate) fn effective_since(
    metric: &MetricDef,
    inferred_since: Option<NaiveDate>,
    global_since: Option<NaiveDate>,
) -> Option<NaiveDate> {
    let start = metric.since.or(inferred_since)?;
    Some(global_since.map_or(start, |floor| start.max(floor)))
}

/// Explicit metric since, else the global floor. Used by literal-only
/// formulas, which have no inferred start to floor against.
pub(crate) fn explicit_or_global_since(
    metric: &MetricDef,
    global_since: Option<NaiveDate>,
) -> Option<NaiveDate> {
    match (metric.since, global_since) {
        (Some(start), Some(floor)) => Some(start.max(floor)),
        (Some(start), None) => Some(start),
        (None, Some(floor)) => Some(floor),
        (None, None) => None,
    }
}

fn pomodoro_inferred_since(
    index: &StatsIndex,
    clock: StatsClock,
) -> Option<NaiveDate> {
    match clock {
        StatsClock::Worked => index
            .daily_notes
            .iter()
            .filter(|(_, note)| note.has_pomodoros_heading)
            .map(|(date, _)| *date)
            .min(),
        StatsClock::OffClock | StatsClock::Total => index.off_clock_adoption(),
    }
}

fn pomodoro_effective_since(
    metric: &MetricDef,
    adoption: Option<NaiveDate>,
    global_since: Option<NaiveDate>,
) -> Option<NaiveDate> {
    let adoption = adoption?;
    let start = metric.since.unwrap_or(adoption).max(adoption);
    Some(global_since.map_or(start, |floor| start.max(floor)))
}

#[derive(Default)]
struct PomodoroDay {
    total: i64,
    sessions: i64,
    theme_parts: BTreeMap<String, i64>,
    task_type_parts: BTreeMap<String, i64>,
    area_parts: BTreeMap<String, i64>,
    project_parts: BTreeMap<String, i64>,
    root_parent_parts: BTreeMap<String, i64>,
    area_apportioned: BTreeMap<String, i64>,
    project_apportioned: BTreeMap<String, i64>,
    root_parent_apportioned: BTreeMap<String, i64>,
    used_fallback: bool,
    missing_duration: bool,
}

#[derive(Default)]
struct PomodoroDayPair {
    value: PomodoroDay,
    off_clock: PomodoroDay,
}

fn evaluate_pomodoros(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    homes: &HomesEngine<'_>,
    clock: StatsClock,
    theme_sources: &ThemeSources,
) -> Vec<DailyValue> {
    let MetricSpec::Pomodoro {
        measure,
        themes,
        exclude_themes,
        in_notes,
        exclude_in,
        ..
    } = &metric.spec
    else {
        return Vec::new();
    };
    let mut per_day = BTreeMap::<NaiveDate, PomodoroDayPair>::new();
    let wanted: BTreeSet<NaiveDate> = dates.iter().copied().collect();
    for (date, note) in &index.daily_notes {
        if !wanted.contains(date) || !note.has_pomodoros_heading {
            continue;
        }
        let daily_path = Path::new(&note.path);
        for session in &note.closed_pomodoros {
            let Some(session_clock) = session.stats_clock() else {
                continue;
            };
            let include_value = match clock {
                StatsClock::Worked => session_clock == StatsClock::Worked,
                StatsClock::OffClock => session_clock == StatsClock::OffClock,
                StatsClock::Total => true,
            };
            let include_off_clock = session_clock == StatsClock::OffClock
                && matches!(clock, StatsClock::Worked | StatsClock::Total);
            if !include_value && !include_off_clock {
                continue;
            }
            let components = pomodoro_components(session.name.as_deref());
            let selected = components
                .iter()
                .filter(|component| {
                    theme_matches(component, themes, exclude_themes)
                })
                .cloned()
                .collect::<Vec<_>>();
            if selected.is_empty() {
                continue;
            }

            let counted = match measure {
                PomodoroMeasure::Count => None,
                PomodoroMeasure::Minutes => {
                    let (minutes, fallback) = match session.counted_minutes() {
                        Some(minutes) => {
                            let fallback = session.recorded_minutes.is_none()
                                && session_clock == StatsClock::Worked;
                            (Some(i64::from(minutes)), fallback)
                        }
                        None => (None, false),
                    };
                    let Some(minutes) = minutes else {
                        if include_value {
                            per_day
                                .entry(*date)
                                .or_default()
                                .value
                                .missing_duration = true;
                        }
                        continue;
                    };
                    let theme_parts = theme_minute_parts(
                        &components,
                        minutes,
                        themes,
                        exclude_themes,
                    );
                    let counted =
                        theme_parts.iter().map(|(_, share)| *share).sum();
                    Some((counted, fallback, theme_parts))
                }
            };
            let counted_u32 = counted
                .as_ref()
                .map(|(minutes, _, _)| u32::try_from(*minutes).unwrap_or(0));
            let attributed = homes.attribute(session, daily_path, counted_u32);
            // Unlinked sessions never match `in:`; every linked session
            // attributes through its Task Links.
            let bucket = matches!(attributed.homes.kind, SessionKind::Unlinked);
            let kept = if bucket {
                if !in_notes.is_empty() {
                    continue;
                }
                None
            } else {
                let kept = kept_task_indices(
                    &attributed.task_homes,
                    in_notes,
                    exclude_in,
                    index,
                );
                if kept.is_empty() {
                    continue;
                }
                Some(kept)
            };

            let task_type_keys = task_type_keys(
                session.name.as_deref(),
                theme_sources,
                themes,
                exclude_themes,
            );
            let task_type_bucket = task_type_bucket(session.name.as_deref());

            let pair = per_day.entry(*date).or_default();
            if include_value {
                record_pomodoro_session(
                    &mut pair.value,
                    *measure,
                    counted.as_ref(),
                    &selected,
                    &task_type_keys,
                    &task_type_bucket,
                    kept.as_deref(),
                    &attributed,
                    counted_u32,
                );
            }
            if include_off_clock {
                record_pomodoro_session(
                    &mut pair.off_clock,
                    *measure,
                    counted.as_ref(),
                    &selected,
                    &task_type_keys,
                    &task_type_bucket,
                    kept.as_deref(),
                    &attributed,
                    counted_u32,
                );
            }
        }
    }

    dates
        .iter()
        .map(|date| {
            let provisional = *date == today;
            let Some(note) = index.daily_notes.get(date) else {
                return daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::Missing,
                    Some("no daily note".to_string()),
                    provisional,
                    BTreeMap::new(),
                );
            };
            if !note.has_pomodoros_heading {
                return daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::Missing,
                    Some("Pomodoros section missing".to_string()),
                    provisional,
                    BTreeMap::new(),
                );
            }

            let pair = per_day.get(date);
            let day = pair.map(|pair| &pair.value);
            let total = day.map_or(0, |day| match measure {
                PomodoroMeasure::Minutes => day.total,
                PomodoroMeasure::Count => day.sessions,
            });
            let quality = if day.is_some_and(|day| {
                day.used_fallback || day.missing_duration
            }) {
                DataQuality::Partial
            } else {
                DataQuality::Ok
            };
            let reason = match day {
                Some(day) if day.missing_duration && day.used_fallback => {
                    Some("some Pomodoro durations are unavailable; others use range estimates".to_string())
                }
                Some(day) if day.missing_duration => {
                    Some("one or more Pomodoro durations are unavailable".to_string())
                }
                Some(day) if day.used_fallback => {
                    Some("minutes estimated from Pomodoro time ranges".to_string())
                }
                _ => None,
            };
            let value = if matches!(measure, PomodoroMeasure::Minutes)
                && day.is_some_and(|day| day.missing_duration && day.sessions == 0)
            {
                None
            } else {
                Some(total)
            };
            let (parts, apportioned) = day.map_or_else(
                || (BTreeMap::new(), BTreeMap::new()),
                pomodoro_parts,
            );
            let mut value = daily(
                *date,
                value,
                None,
                None,
                quality,
                reason,
                provisional,
                parts,
            );
            value.apportioned = apportioned;
            value.clock = Some(clock);
            if clock != StatsClock::OffClock {
                let off = pair.map(|pair| match measure {
                    PomodoroMeasure::Minutes => pair.off_clock.total,
                    PomodoroMeasure::Count => pair.off_clock.sessions,
                });
                value.off_clock = off.filter(|minutes| *minutes > 0);
                if clock == StatsClock::Total {
                    value.off_clock_parts = pair
                        .map(|pair| pomodoro_parts(&pair.off_clock).0)
                        .unwrap_or_default();
                }
            }
            value
        })
        .collect()
}

type DimensionParts = BTreeMap<String, BTreeMap<String, i64>>;
type CountedShare = (i64, bool, Vec<(String, i64)>);

fn pomodoro_parts(day: &PomodoroDay) -> (DimensionParts, DimensionParts) {
    let mut parts = BTreeMap::new();
    if !day.area_parts.is_empty() {
        parts.insert("area".to_string(), day.area_parts.clone());
    }
    if !day.root_parent_parts.is_empty() {
        parts.insert("root_parent".to_string(), day.root_parent_parts.clone());
    }
    if !day.project_parts.is_empty() {
        parts.insert("project".to_string(), day.project_parts.clone());
    }
    if !day.theme_parts.is_empty() {
        parts.insert("theme".to_string(), day.theme_parts.clone());
    }
    if !day.task_type_parts.is_empty() {
        parts.insert("task_type".to_string(), day.task_type_parts.clone());
    }
    let mut apportioned = BTreeMap::new();
    if !day.area_apportioned.is_empty() {
        apportioned.insert("area".to_string(), day.area_apportioned.clone());
    }
    if !day.root_parent_apportioned.is_empty() {
        apportioned.insert(
            "root_parent".to_string(),
            day.root_parent_apportioned.clone(),
        );
    }
    if !day.project_apportioned.is_empty() {
        apportioned
            .insert("project".to_string(), day.project_apportioned.clone());
    }
    (parts, apportioned)
}

#[allow(clippy::too_many_arguments)]
fn record_pomodoro_session(
    day: &mut PomodoroDay,
    measure: PomodoroMeasure,
    counted: Option<&CountedShare>,
    selected: &[String],
    task_type_keys: &[String],
    task_type_bucket: &str,
    kept: Option<&[usize]>,
    attributed: &crate::native::pomodoro_homes::SessionHomes,
    counted_u32: Option<u32>,
) {
    match measure {
        PomodoroMeasure::Count => {
            day.sessions = day.sessions.saturating_add(1);
            add_part(&mut day.theme_parts, selected[0].clone(), 1);
            if let Some(first) = task_type_keys.first() {
                add_part(&mut day.task_type_parts, first.clone(), 1);
            } else {
                add_part(
                    &mut day.task_type_parts,
                    task_type_bucket.to_string(),
                    1,
                );
            }
            let split = match kept {
                Some(kept) => {
                    let pairs = kept
                        .iter()
                        .map(|&index| (attributed.task_homes[index].clone(), 0))
                        .collect::<Vec<_>>();
                    split_from_kept(&pairs, false)
                }
                None => split_from_homes(attributed, false),
            };
            if let Some(project) = split.lead_project {
                add_part(&mut day.project_parts, project, 1);
            }
            if let Some(area) = split.lead_area {
                add_part(&mut day.area_parts, area, 1);
            }
            if let Some(root) = split.lead_root_parent {
                add_part(&mut day.root_parent_parts, root, 1);
            }
        }
        PomodoroMeasure::Minutes => {
            let Some((counted, fallback, original_theme_parts)) = counted
            else {
                return;
            };
            let (contrib, theme_parts, split) = match kept {
                Some(kept) if kept.len() < attributed.task_homes.len() => {
                    let shares = split_minutes(
                        counted_u32.unwrap_or(0),
                        attributed.task_homes.len(),
                    );
                    let pairs = kept
                        .iter()
                        .map(|&index| {
                            (
                                attributed.task_homes[index].clone(),
                                shares.get(index).copied().unwrap_or(0),
                            )
                        })
                        .collect::<Vec<_>>();
                    let contrib = i64::from(
                        pairs.iter().map(|(_, minutes)| *minutes).sum::<u32>(),
                    );
                    (
                        contrib,
                        resplit_theme_minutes(selected, contrib),
                        split_from_kept(&pairs, true),
                    )
                }
                _ => (
                    *counted,
                    original_theme_parts.clone(),
                    split_from_homes(attributed, true),
                ),
            };
            day.sessions = day.sessions.saturating_add(1);
            day.used_fallback |= *fallback;
            day.total = day.total.saturating_add(contrib);
            for (component, share) in theme_parts {
                add_part(&mut day.theme_parts, component, share);
            }
            if task_type_keys.is_empty() {
                if contrib > 0 {
                    add_part(
                        &mut day.task_type_parts,
                        task_type_bucket.to_string(),
                        contrib,
                    );
                }
            } else {
                for (key, share) in
                    split_task_type_minutes(contrib, task_type_keys)
                {
                    if share > 0 {
                        add_part(&mut day.task_type_parts, key, share);
                    }
                }
            }
            for (key, value) in split.project {
                add_part(&mut day.project_parts, key, value);
            }
            for (key, value) in split.area {
                add_part(&mut day.area_parts, key, value);
            }
            for (key, value) in split.project_apportioned {
                add_part(&mut day.project_apportioned, key, value);
            }
            for (key, value) in split.area_apportioned {
                add_part(&mut day.area_apportioned, key, value);
            }
            for (key, value) in split.root_parent {
                add_part(&mut day.root_parent_parts, key, value);
            }
            for (key, value) in split.root_parent_apportioned {
                add_part(&mut day.root_parent_apportioned, key, value);
            }
        }
    }
}

fn pomodoro_components(name: Option<&str>) -> Vec<String> {
    let components = name
        .map(crate::native::plan_budget::split_components)
        .unwrap_or_default()
        .into_iter()
        .map(|component| component.to_ascii_uppercase())
        .collect::<Vec<_>>();
    if components.is_empty() {
        vec!["(unnamed)".to_string()]
    } else {
        components
    }
}

/// Distinct configured type keys for one Pomodoro name, in name order.
///
/// The vocabulary comes from `sources`: with a configured `types:` block
/// only its names are types, otherwise every non-inventory component is a
/// type. The result is restricted to the metric's `themes:` /
/// `exclude_themes:` selection, so filtered metrics split only their own
/// total. Labels never take a share.
fn task_type_keys(
    name: Option<&str>,
    sources: &ThemeSources,
    themes: &[String],
    exclude_themes: &[String],
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut keys = Vec::new();
    for component in type_components(name, sources) {
        if !component.is_type {
            continue;
        }
        if !theme_matches(&component.name, themes, exclude_themes) {
            continue;
        }
        if seen.insert(component.key.clone()) {
            keys.push(component.key);
        }
    }
    keys
}

/// Bucket for a session with no type key: `@unnamed` for no name (or
/// `(unnamed)`), `@other_names` for a named but label-only session.
fn task_type_bucket(name: Option<&str>) -> String {
    match name {
        None => "@unnamed".to_string(),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed == "(unnamed)" {
                "@unnamed".to_string()
            } else {
                "@other_names".to_string()
            }
        }
    }
}

/// Evenly split counted minutes over distinct type keys; the first key
/// gets the remainder, exactly like the theme split.
fn split_task_type_minutes(
    minutes: i64,
    keys: &[String],
) -> Vec<(String, i64)> {
    if keys.is_empty() {
        return Vec::new();
    }
    let count = i64::try_from(keys.len()).unwrap_or(1).max(1);
    let each = minutes / count;
    let remainder = minutes % count;
    keys.iter()
        .enumerate()
        .map(|(position, key)| {
            let share = each + i64::from(position == 0) * remainder;
            (key.clone(), share)
        })
        .collect()
}

fn theme_matches(
    component: &str,
    themes: &[String],
    exclude: &[String],
) -> bool {
    let has_included = themes.is_empty()
        || themes.iter().any(|theme| {
            component.eq_ignore_ascii_case(theme.trim().trim_start_matches('#'))
        });
    let excluded = exclude.iter().any(|theme| {
        component.eq_ignore_ascii_case(theme.trim().trim_start_matches('#'))
    });
    has_included && !excluded
}

fn kept_task_indices(
    task_homes: &[Home],
    in_notes: &[String],
    exclude_in: &[String],
    index: &StatsIndex,
) -> Vec<usize> {
    task_homes
        .iter()
        .enumerate()
        .filter(|(_, home)| {
            let included = in_notes.is_empty()
                || home_chain_matches(home, in_notes, index);
            let excluded = !exclude_in.is_empty()
                && home_chain_matches(home, exclude_in, index);
            included && !excluded
        })
        .map(|(index, _)| index)
        .collect()
}

fn home_chain_matches(
    home: &Home,
    notes: &[String],
    index: &StatsIndex,
) -> bool {
    notes.iter().any(|target| {
        home.residence_chain
            .iter()
            .any(|path| note_target_matches(index, target, path))
            || note_target_matches(index, target, &home.key)
    })
}

fn theme_minute_parts(
    components: &[String],
    minutes: i64,
    themes: &[String],
    exclude_themes: &[String],
) -> Vec<(String, i64)> {
    let count = i64::try_from(components.len()).unwrap_or(1).max(1);
    let each = minutes / count;
    let remainder = minutes % count;
    components
        .iter()
        .enumerate()
        .filter(|(_, component)| {
            theme_matches(component, themes, exclude_themes)
        })
        .map(|(position, component)| {
            let share = each + i64::from(position == 0) * remainder;
            (component.clone(), share)
        })
        .collect()
}

fn resplit_theme_minutes(
    selected: &[String],
    minutes: i64,
) -> Vec<(String, i64)> {
    if selected.is_empty() {
        return Vec::new();
    }
    let count = i64::try_from(selected.len()).unwrap_or(1).max(1);
    let each = minutes / count;
    let remainder = minutes % count;
    selected
        .iter()
        .enumerate()
        .map(|(position, component)| {
            let share = each + i64::from(position == 0) * remainder;
            (component.clone(), share)
        })
        .collect()
}

fn task_since(
    metric: &MetricDef,
    index: &StatsIndex,
    homes: &HomesEngine<'_>,
) -> Option<NaiveDate> {
    let MetricSpec::Tasks { event, .. } = &metric.spec else {
        return None;
    };
    index
        .tasks
        .iter()
        .filter(|task| task_matches(metric, index, task, homes))
        .filter_map(|task| task_event_date(task, *event))
        .filter(|date| date.diagnostic == DateDiagnostic::Ok)
        .filter_map(|date| date.date)
        .min()
}

fn evaluate_tasks(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    since: Option<NaiveDate>,
    homes: &HomesEngine<'_>,
) -> Vec<DailyValue> {
    let MetricSpec::Tasks { event, .. } = &metric.spec else {
        return Vec::new();
    };
    let mut counts = BTreeMap::<NaiveDate, i64>::new();
    let mut parts =
        BTreeMap::<NaiveDate, BTreeMap<String, BTreeMap<String, i64>>>::new();
    for task in &index.tasks {
        if !task_matches(metric, index, task, homes) {
            continue;
        }
        let Some(date) = task_event_date(task, *event) else {
            continue;
        };
        if date.diagnostic != DateDiagnostic::Ok {
            continue;
        }
        let Some(date) = date.date else {
            continue;
        };
        *counts.entry(date).or_default() += 1;
        let parts_for_day = parts.entry(date).or_default();
        let kind = match task.task_kind {
            TaskKindPart::Task => "task",
            TaskKindPart::Prj => "prj",
            TaskKindPart::Ref => "ref",
        };
        add_dimension_part(parts_for_day, "kind", kind, 1);
        add_dimension_part(parts_for_day, "note", &task.source_path, 1);
        let home = homes.home_for_task(
            &task.source_path,
            task.line_number,
            &task.line,
        );
        add_dimension_part(parts_for_day, "area", &home.area, 1);
        add_dimension_part(parts_for_day, "root_parent", &home.root_parent, 1);
        add_dimension_part(parts_for_day, "project", &home.key, 1);
    }

    dates
        .iter()
        .map(|date| {
            let provisional = *date == today;
            if since.is_some_and(|start| *date < start) {
                return daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::NotTracked,
                    Some("before tracking began".to_string()),
                    provisional,
                    BTreeMap::new(),
                );
            }
            if since.is_none() {
                return daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::Missing,
                    Some(
                        "no qualifying task event has been recorded"
                            .to_string(),
                    ),
                    provisional,
                    BTreeMap::new(),
                );
            }
            daily(
                *date,
                Some(*counts.get(date).unwrap_or(&0)),
                None,
                None,
                DataQuality::Ok,
                None,
                provisional,
                parts.get(date).cloned().unwrap_or_default(),
            )
        })
        .collect()
}

fn task_event_date(
    task: &IndexedTask,
    event: TaskEvent,
) -> Option<&DatedValue> {
    match event {
        TaskEvent::Created => Some(&task.created),
        TaskEvent::Done if task.status_type == "DONE" => Some(&task.done),
        TaskEvent::Dropped if task.status_type == "CANCELLED" => {
            Some(&task.cancelled)
        }
        TaskEvent::Done | TaskEvent::Dropped => None,
    }
}

fn task_matches(
    metric: &MetricDef,
    index: &StatsIndex,
    task: &IndexedTask,
    homes: &HomesEngine<'_>,
) -> bool {
    let MetricSpec::Tasks {
        tags_any,
        tags_all,
        in_notes,
        task_kind,
        recurring,
        ..
    } = &metric.spec
    else {
        return false;
    };
    if is_daily_gtd_task(task)
        || match recurring {
            RecurringFilter::Exclude => task.recurring,
            RecurringFilter::Only => !task.recurring,
            RecurringFilter::Include => false,
        }
    {
        return false;
    }
    if task_kind.is_some_and(|filter| !kind_matches(filter, task.task_kind)) {
        return false;
    }
    let tags = task
        .tags
        .iter()
        .map(|tag| tag.trim_start_matches('#').to_lowercase())
        .collect::<BTreeSet<_>>();
    if !tags_any.is_empty()
        && !tags_any.iter().any(|tag| {
            tags.contains(&tag.trim().trim_start_matches('#').to_lowercase())
        })
    {
        return false;
    }
    if !tags_all.iter().all(|tag| {
        tags.contains(&tag.trim().trim_start_matches('#').to_lowercase())
    }) {
        return false;
    }
    if in_notes.is_empty() {
        return true;
    }
    let home =
        homes.home_for_task(&task.source_path, task.line_number, &task.line);
    if matches!(parse_task_root(&task.line), TaskRootState::Set { .. }) {
        return home_chain_matches(&home, in_notes, index);
    }
    let mut paths = vec![task.source_path.as_str()];
    let ancestors = index.parent_ancestors(&task.source_path);
    paths.extend(ancestors.iter().map(String::as_str));
    in_notes.iter().any(|target| {
        paths
            .iter()
            .any(|path| note_target_matches(index, target, path))
    })
}

fn is_daily_gtd_task(task: &IndexedTask) -> bool {
    task.block_id
        .as_deref()
        .is_some_and(|id| id.eq_ignore_ascii_case("gtd"))
        && canonical_daily_date(&task.source_path).is_some()
}

fn kind_matches(filter: TaskKindFilter, kind: TaskKindPart) -> bool {
    matches!(
        (filter, kind),
        (TaskKindFilter::Task, TaskKindPart::Task)
            | (TaskKindFilter::Prj, TaskKindPart::Prj)
            | (TaskKindFilter::Ref, TaskKindPart::Ref)
    )
}

fn note_target_matches(index: &StatsIndex, target: &str, path: &str) -> bool {
    let normalize = |value: &str| {
        let value = value.trim();
        let value = value
            .strip_prefix("[[")
            .and_then(|value| value.strip_suffix("]]"))
            .unwrap_or(value);
        let value = value.split_once('|').map_or(value, |(name, _)| name);
        let value = value.split_once('#').map_or(value, |(name, _)| name);
        let value = value.strip_prefix("./").unwrap_or(value);
        value.trim_end_matches(".md").to_lowercase()
    };
    let target = normalize(target);
    let path_normalized = normalize(path);
    if target == path_normalized {
        return true;
    }
    if target.contains('/') {
        let resolved = index
            .note_index
            .resolve(None, &target)
            .map(|resolved| normalize(&resolved.to_string_lossy()));
        return resolved.as_deref() == Some(path_normalized.as_str());
    }
    target.rsplit('/').next() == path_normalized.rsplit('/').next()
}

struct ChecklistResult {
    since: Option<NaiveDate>,
    values: Vec<DailyValue>,
    warnings: Vec<StatsWarning>,
}

#[derive(Debug)]
struct ChecklistInstance {
    chore: String,
    interval_start: NaiveDate,
    completion: Option<NaiveDate>,
}

fn checklist_since(
    metric: &MetricDef,
    index: &StatsIndex,
    today: NaiveDate,
) -> Option<NaiveDate> {
    collect_checklist_instances(metric, index)
        .0
        .into_iter()
        .map(|instance| instance.interval_start)
        .filter(|date| *date <= today)
        .min()
}

fn evaluate_checklist(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    since: Option<NaiveDate>,
) -> ChecklistResult {
    let MetricSpec::Checklist { measure, .. } = &metric.spec else {
        return ChecklistResult {
            since: None,
            values: Vec::new(),
            warnings: Vec::new(),
        };
    };
    let (instances, undatable, cancelled) =
        collect_checklist_instances(metric, index);
    let mut due_by_day = BTreeMap::<NaiveDate, BTreeSet<String>>::new();
    let mut met_by_day = BTreeMap::<NaiveDate, BTreeSet<String>>::new();
    for instance in &instances {
        if instance.interval_start > today {
            continue;
        }
        for date in dates.iter().copied().filter(|date| {
            *date >= instance.interval_start
                && *date <= today
                && instance
                    .completion
                    .is_none_or(|completion| *date <= completion)
        }) {
            due_by_day
                .entry(date)
                .or_default()
                .insert(instance.chore.clone());
            if instance.completion == Some(date) {
                met_by_day
                    .entry(date)
                    .or_default()
                    .insert(instance.chore.clone());
            }
        }
    }

    let values = dates
        .iter()
        .map(|date| {
            let provisional = *date == today;
            if since.is_some_and(|start| *date < start) {
                let mut value = daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::NotTracked,
                    Some("before tracking began".to_string()),
                    provisional,
                    BTreeMap::new(),
                );
                value.checklist_state = Some(ChecklistState::NotTracked);
                return value;
            }
            let due = due_by_day.get(date);
            let met = met_by_day.get(date);
            let due_count = due.map_or(0, BTreeSet::len);
            let met_count = met.map_or(0, BTreeSet::len);
            if due_count == 0 {
                let state = if since.is_none() {
                    ChecklistState::Missing
                } else {
                    ChecklistState::NotDue
                };
                let mut value = daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::Missing,
                    Some(if since.is_none() {
                        "no matching checklist instance has been recorded"
                            .to_string()
                    } else {
                        "nothing due".to_string()
                    }),
                    provisional,
                    BTreeMap::new(),
                );
                value.checklist_state = Some(state);
                return value;
            }

            let due_i64 = i64::try_from(due_count).unwrap_or(i64::MAX);
            let met_i64 = i64::try_from(met_count).unwrap_or(i64::MAX);
            let (value, num, den) = match measure {
                ChecklistMeasure::Ratio => {
                    let basis_points = (i128::from(met_i64) * 10_000
                        + i128::from(due_i64) / 2)
                        / i128::from(due_i64);
                    (
                        Some(i64::try_from(basis_points).unwrap_or(i64::MAX)),
                        Some(met_i64),
                        Some(due_i64),
                    )
                }
                ChecklistMeasure::Count => (Some(met_i64), None, None),
                ChecklistMeasure::Bool => {
                    (Some(i64::from(met_count == due_count)), None, None)
                }
            };
            let mut parts = BTreeMap::new();
            for chore in due.into_iter().flatten() {
                let dimension = if met.is_some_and(|met| met.contains(chore)) {
                    "met"
                } else {
                    "missed"
                };
                add_dimension_part(&mut parts, dimension, chore, 1);
            }
            let mut point = daily(
                *date,
                value,
                num,
                den,
                DataQuality::Ok,
                None,
                provisional,
                parts,
            );
            point.checklist_state = Some(if met_count == due_count {
                ChecklistState::Met
            } else {
                ChecklistState::Missed
            });
            point
        })
        .collect();

    let mut warnings = Vec::new();
    if undatable > 0 || cancelled > 0 {
        let mut issues = Vec::new();
        if undatable > 0 {
            issues.push(format!(
                "{undatable} matching checklist instance(s) have no usable interval"
            ));
        }
        if cancelled > 0 {
            issues.push(format!(
                "{cancelled} matching cancelled checklist instance(s) were excluded"
            ));
        }
        warnings.push(StatsWarning {
            code: "checklist_limitation".to_string(),
            metric: Some(metric.id.clone()),
            date: None,
            message: issues.join("; "),
        });
    }
    ChecklistResult {
        since,
        values,
        warnings,
    }
}

fn collect_checklist_instances(
    metric: &MetricDef,
    index: &StatsIndex,
) -> (Vec<ChecklistInstance>, usize, usize) {
    let MetricSpec::Checklist {
        tags, match_text, ..
    } = &metric.spec
    else {
        return (Vec::new(), 0, 0);
    };
    let match_text = match_text.as_deref().map(normalize_text);
    let mut instances = Vec::new();
    let mut undatable = 0usize;
    let mut cancelled = 0usize;
    for task in &index.tasks {
        let task_tags = task
            .tags
            .iter()
            .map(|tag| tag.trim_start_matches('#'))
            .collect::<Vec<_>>();
        if !tags.iter().all(|tag| {
            task_tags.iter().any(|task_tag| {
                task_tag
                    .eq_ignore_ascii_case(tag.trim().trim_start_matches('#'))
            })
        }) {
            continue;
        }
        let chore = chore_identity(task);
        if match_text
            .as_deref()
            .is_some_and(|needle| !chore.contains(needle))
        {
            continue;
        }
        if task.status_type == "CANCELLED" {
            cancelled += 1;
            continue;
        }
        let start_field = if task.scheduled.raw.is_some() {
            &task.scheduled
        } else {
            &task.created
        };
        let Some(start) = start_field.date else {
            undatable += 1;
            continue;
        };
        if start_field.diagnostic == DateDiagnostic::Malformed {
            undatable += 1;
            continue;
        }
        let completion = if task.status_type == "DONE"
            && task.done.diagnostic == DateDiagnostic::Ok
        {
            task.done.date
        } else if task.status_type == "DONE" {
            undatable += 1;
            continue;
        } else {
            None
        };
        let interval_start = match completion {
            Some(completion) if completion < start => completion,
            _ => start,
        };
        instances.push(ChecklistInstance {
            chore,
            interval_start,
            completion,
        });
    }
    (instances, undatable, cancelled)
}

fn chore_identity(task: &IndexedTask) -> String {
    static INLINE_FIELD: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| {
            Regex::new(r"\[[A-Za-z][A-Za-z0-9_-]*::[^\]]*\]")
                .expect("valid inline-field regex")
        });
    static TAG: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"(?:^|\s)#[^\s!@#$%^&*(),.?":{}|<>]+"#)
            .expect("valid hashtag regex")
    });
    static BLOCK: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\s+\^[A-Za-z0-9-]+\s*$").expect("valid block-id regex")
    });
    let without_fields = INLINE_FIELD.replace_all(&task.description, " ");
    let without_tags = TAG.replace_all(&without_fields, " ");
    let without_block = BLOCK.replace_all(&without_tags, " ");
    let identity = without_block
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if identity.is_empty() {
        "(unnamed checklist item)".to_string()
    } else {
        identity
    }
}

fn field_since(metric: &MetricDef, index: &StatsIndex) -> Option<NaiveDate> {
    let MetricSpec::Field { field, source } = &metric.spec else {
        return None;
    };
    index
        .daily_notes
        .iter()
        .filter(|(_, note)| selected_field(note, field, *source).is_some())
        .map(|(date, _)| *date)
        .min()
}

fn evaluate_fields(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    since: Option<NaiveDate>,
) -> Vec<DailyValue> {
    let MetricSpec::Field { field, source } = &metric.spec else {
        return Vec::new();
    };
    dates
        .iter()
        .map(|date| {
            let provisional = *date == today;
            if since.is_some_and(|start| *date < start) {
                return daily(
                    *date,
                    None,
                    None,
                    None,
                    DataQuality::NotTracked,
                    Some("before tracking began".to_string()),
                    provisional,
                    BTreeMap::new(),
                );
            }
            let note = index.daily_notes.get(date);
            let raw =
                note.and_then(|note| selected_field(note, field, *source));
            // A percent is kept as a share of 100, so days pool to a mean.
            let percent = raw
                .filter(|_| metric.unit == MetricUnit::Ratio)
                .and_then(|raw| parse_nonnegative_integer(raw.trim()))
                .filter(|percent| percent.checked_mul(100).is_some());
            let value = match percent {
                Some(percent) => Some(percent * 100),
                None => raw.and_then(|raw| parse_field_value(raw, metric.unit)),
            };
            let collected = metric.collected_from.is_some();
            // A day is collected the night after it ends, and only when it
            // has a note.
            let pending = collected
                && value.is_none()
                && (provisional
                    || (note.is_some() && date.succ_opt() == Some(today)));
            let reason = match (value, raw, note) {
                (Some(_), _, _) => None,
                _ if pending => Some("not collected yet".to_string()),
                (None, Some(raw), _) => Some(format!(
                    "field {field:?} has invalid {} value {raw:?}",
                    match metric.unit {
                        MetricUnit::Ratio => "percent",
                        unit => unit_name(unit),
                    }
                )),
                (None, None, None) => Some("no daily note".to_string()),
                (None, None, Some(_)) if collected => {
                    Some("not collected".to_string())
                }
                (None, None, Some(_)) => {
                    Some(format!("field {field:?} is absent"))
                }
            };
            let quality = if value.is_some() {
                DataQuality::Ok
            } else {
                DataQuality::Missing
            };
            DailyValue {
                pending,
                ..daily(
                    *date,
                    value,
                    percent,
                    percent.map(|_| 100),
                    quality,
                    reason,
                    provisional,
                    BTreeMap::new(),
                )
            }
        })
        .collect()
}

fn selected_field<'a>(
    note: &'a DailyNoteInputs,
    field: &str,
    source: FieldSource,
) -> Option<&'a str> {
    match source {
        FieldSource::Frontmatter => note.frontmatter_fields.get(field),
        FieldSource::Inline => note.inline_fields.get(field),
        FieldSource::Either => note
            .frontmatter_fields
            .get(field)
            .or_else(|| note.inline_fields.get(field)),
    }
    .map(String::as_str)
}

fn parse_field_value(raw: &str, unit: MetricUnit) -> Option<i64> {
    let raw = raw.trim();
    match unit {
        MetricUnit::Count => parse_nonnegative_integer(raw),
        MetricUnit::Minutes => parse_minutes(raw),
        MetricUnit::Bool => match raw.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => Some(1),
            "0" | "false" | "no" => Some(0),
            _ => None,
        },
        MetricUnit::Signed | MetricUnit::Ratio => None,
    }
}

pub(crate) fn parse_nonnegative_integer(value: &str) -> Option<i64> {
    if value.is_empty() || value.starts_with('-') || value.starts_with('+') {
        return None;
    }
    value.parse::<i64>().ok()
}

fn parse_minutes(value: &str) -> Option<i64> {
    if let Some(integer) = parse_nonnegative_integer(value) {
        return Some(integer);
    }
    static DURATION: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| {
            Regex::new(r"^(?:(\d+)h)?(?:\s*(\d+)m)?$")
                .expect("valid duration regex")
        });
    let captures = DURATION.captures(value)?;
    let hours_part = captures.get(1);
    let minutes_part = captures.get(2);
    if hours_part.is_none() && minutes_part.is_none() {
        return None;
    }
    let hours = match hours_part {
        Some(part) => part.as_str().parse::<i64>().ok()?,
        None => 0,
    };
    let minutes = match minutes_part {
        Some(part) => part.as_str().parse::<i64>().ok()?,
        None => 0,
    };
    if hours_part.is_some() && minutes >= 60 {
        return None;
    }
    hours.checked_mul(60)?.checked_add(minutes)
}

fn normalize_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn unit_name(unit: MetricUnit) -> &'static str {
    match unit {
        MetricUnit::Count => "count",
        MetricUnit::Signed => "signed",
        MetricUnit::Minutes => "minutes",
        MetricUnit::Bool => "bool",
        MetricUnit::Ratio => "ratio",
    }
}

#[allow(clippy::too_many_arguments)]
fn daily(
    date: NaiveDate,
    value: Option<i64>,
    num: Option<i64>,
    den: Option<i64>,
    quality: DataQuality,
    reason: Option<String>,
    provisional: bool,
    parts: BTreeMap<String, BTreeMap<String, i64>>,
) -> DailyValue {
    DailyValue {
        date,
        value,
        num,
        den,
        quality,
        reason,
        provisional,
        pending: false,
        parts,
        apportioned: BTreeMap::new(),
        checklist_state: None,
        off_clock: None,
        off_clock_parts: BTreeMap::new(),
        clock: None,
    }
}

fn add_part(parts: &mut BTreeMap<String, i64>, key: String, value: i64) {
    *parts.entry(key).or_default() += value;
}

fn add_dimension_part(
    parts: &mut BTreeMap<String, BTreeMap<String, i64>>,
    dimension: &str,
    key: &str,
    value: i64,
) {
    *parts
        .entry(dimension.to_string())
        .or_default()
        .entry(key.to_string())
        .or_default() += value;
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use chrono::NaiveDate;

    use super::*;
    use crate::native::{
        config::parse_stats_config, stats::registry::build_registry,
    };

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, day).unwrap()
    }

    fn builtin(id: &str) -> MetricDef {
        let config =
            parse_stats_config("stats:\n", Path::new("/config.yml")).unwrap();
        build_registry(&config).get(id).unwrap().clone()
    }

    fn custom_metric(yaml: &str, id: &str) -> MetricDef {
        let config = parse_stats_config(
            &format!("stats:\n  metrics:\n    {id}:\n{}", indent(yaml)),
            Path::new("/config.yml"),
        )
        .unwrap();
        build_registry(&config).get(id).unwrap().clone()
    }

    fn indent(yaml: &str) -> String {
        yaml.lines().map(|line| format!("      {line}\n")).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn task(
        path: &str,
        status: &str,
        created: Option<&str>,
        done: Option<&str>,
        cancelled: Option<&str>,
        scheduled: Option<&str>,
        description: &str,
        tags: &[&str],
        block_id: Option<&str>,
        kind: TaskKindPart,
    ) -> IndexedTask {
        let dated = |raw: Option<&str>| {
            let raw = raw.map(str::to_string);
            let has_raw = raw.is_some();
            let parsed = raw.as_deref().and_then(|value| {
                NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
            });
            DatedValue {
                raw,
                date: parsed,
                diagnostic: if parsed.is_some() {
                    DateDiagnostic::Ok
                } else if has_raw {
                    DateDiagnostic::Malformed
                } else {
                    DateDiagnostic::Missing
                },
            }
        };
        IndexedTask {
            source_path: path.to_string(),
            archive_path: None,
            status_type: status.to_string(),
            created: dated(created),
            done: dated(done),
            cancelled: dated(cancelled),
            scheduled: dated(scheduled),
            recurring: false,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            block_id: block_id.map(str::to_string),
            description: description.to_string(),
            task_kind: kind,
            line_number: 1,
            line: String::new(),
        }
    }

    #[test]
    fn pomodoro_minutes_prefer_recorded_duration_and_split_odd_minutes() {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![
                    super::super::index::PomodoroSession {
                        name: Some("SASE + GTD".to_string()),
                        recorded_minutes: Some(7),
                        range_minutes: Some(30),
                        time_range: Some("0900-0907".to_string()),
                        line: 2,
                        links: Vec::new(),
                        clock: crate::native::capture::SessionClock::Worked {
                            minutes: 0,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: false,
                    },
                    super::super::index::PomodoroSession {
                        name: Some("GTD".to_string()),
                        recorded_minutes: None,
                        range_minutes: Some(25),
                        time_range: Some("0800-0825".to_string()),
                        line: 3,
                        links: Vec::new(),
                        clock: crate::native::capture::SessionClock::OffClock {
                            minutes: 0,
                            stamped: true,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: true,
                    },
                ],
                ..DailyNoteInputs::default()
            },
        );
        let metric = custom_metric(
            "label: GTD minutes\nkind: pomodoro\nmeasure: minutes\nthemes: [GTD]\nunit: minutes",
            "gtd_minutes",
        );
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        let value = &result.values[0];
        // The 7m composite splits 4m to SASE and 3m to GTD. The untracked
        // second session is excluded from minutes and quality stays ok.
        assert_eq!(value.value, Some(3));
        assert_eq!(value.parts["theme"]["GTD"], 3);
        assert_eq!(value.quality, DataQuality::Ok);
        assert_eq!(result.since, Some(date(10)));
    }

    #[test]
    fn theme_shares_keep_the_original_split_without_a_home_filter() {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![super::super::index::PomodoroSession {
                    name: Some("A + B + C".to_string()),
                    recorded_minutes: Some(50),
                    range_minutes: Some(50),
                    time_range: Some("0800-0850".to_string()),
                    line: 2,
                    links: vec![crate::native::pomodoro_homes::SessionLink {
                        target: "task".to_string(),
                        block_id: "one".to_string(),
                        line: 3,
                        embedded: false,
                    }],
                    clock: crate::native::capture::SessionClock::Worked {
                        minutes: 0,
                    },
                    stamp: crate::native::capture::ClockStamp::Keyed,
                    untracked: false,
                }],
                ..DailyNoteInputs::default()
            },
        );
        let metric = custom_metric(
            "label: AC themes\nkind: pomodoro\nmeasure: minutes\nthemes: [A, C]\nunit: minutes",
            "ac_themes",
        );
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        let value = &result.values[0];
        assert_eq!(value.value, Some(34));
        assert_eq!(value.parts["theme"]["A"], 18);
        assert_eq!(value.parts["theme"]["C"], 16);
    }

    #[test]
    fn review_time_keeps_only_gtd_daily_shares() {
        use std::path::PathBuf;
        let mut index = StatsIndex::default();
        index.note_index = crate::native::vault_links::NoteIndex::from_paths([
            PathBuf::from("gtd.md"),
            PathBuf::from("gtd_daily.md"),
            PathBuf::from("2026/20261010.md"),
        ]);
        index.buffers = vec![
            (
                "gtd.md".to_string(),
                "---\ntype: [[area]]\ncolor: orange\n---\n".to_string(),
            ),
            (
                "gtd_daily.md".to_string(),
                "---\ntype: [[area]]\nparent: [[gtd]]\n---\n".to_string(),
            ),
            (
                "2026/20261010.md".to_string(),
                "# 2026-10-10\n\n- [ ] #task [[gtd_daily]] [root:: gtd_daily] [created:: 2026-10-10] ^gtd\n".to_string(),
            ),
        ];
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![
                    super::super::index::PomodoroSession {
                        name: Some("PLAN".to_string()),
                        recorded_minutes: Some(25),
                        range_minutes: Some(25),
                        time_range: Some("0800-0825".to_string()),
                        line: 2,
                        links: Vec::new(),
                        clock: crate::native::capture::SessionClock::Worked {
                            minutes: 0,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: false,
                    },
                    super::super::index::PomodoroSession {
                        name: Some("PLAN".to_string()),
                        recorded_minutes: Some(10),
                        range_minutes: Some(10),
                        time_range: Some("0900-0910".to_string()),
                        line: 3,
                        links: vec![
                            crate::native::pomodoro_homes::SessionLink {
                                target: "2026/20261010".to_string(),
                                block_id: "gtd".to_string(),
                                line: 4,
                                embedded: false,
                            },
                        ],
                        clock: crate::native::capture::SessionClock::Worked {
                            minutes: 0,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: false,
                    },
                ],
                ..DailyNoteInputs::default()
            },
        );
        let metric = builtin("review_time");
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        // The unlinked PLAN session never matches `in:`; only the session
        // linking the rooted ^gtd counts.
        assert_eq!(result.values[0].value, Some(10));
        assert_eq!(result.values[0].parts["theme"]["PLAN"], 10);
        assert_eq!(result.values[0].parts["project"]["gtd_daily.md"], 10);
        assert_eq!(result.values[0].parts["root_parent"]["gtd_daily.md"], 10);
    }

    #[test]
    fn pomodoro_missing_section_empty_section_and_unreadable_time_are_distinct()
    {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: Vec::new(),
                ..DailyNoteInputs::default()
            },
        );
        index.daily_notes.insert(
            date(11),
            DailyNoteInputs {
                path: "2026/20261011.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![super::super::index::PomodoroSession {
                    name: Some("GTD".to_string()),
                    recorded_minutes: None,
                    range_minutes: None,
                    time_range: None,
                    line: 2,
                    links: Vec::new(),
                    clock: crate::native::capture::SessionClock::Worked {
                        minutes: 0,
                    },
                    stamp: crate::native::capture::ClockStamp::Keyed,
                    untracked: false,
                }],
                ..DailyNoteInputs::default()
            },
        );
        let metric = builtin("worked");
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(9), date(10), date(11), date(12)],
            date(12),
            None,
        )
        .unwrap();
        assert_eq!(result.values[0].quality, DataQuality::NotTracked);
        assert_eq!(result.values[1].value, Some(0));
        assert_eq!(result.values[1].quality, DataQuality::Ok);
        assert_eq!(result.values[2].value, None);
        assert_eq!(result.values[2].quality, DataQuality::Partial);
        assert_eq!(result.values[3].reason.as_deref(), Some("no daily note"));

        let mut no_section = StatsIndex::default();
        no_section.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                ..DailyNoteInputs::default()
            },
        );
        let result =
            evaluate_metric(&metric, &no_section, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(
            result.values[0].reason.as_deref(),
            Some("Pomodoros section missing")
        );
    }

    #[test]
    fn task_events_filter_status_recurring_tags_kind_archive_and_gtd() {
        let mut index = StatsIndex::default();
        index.tasks = vec![
            task(
                "done/2026/20261010_done.md",
                "DONE",
                Some("2026-10-09"),
                Some("2026-10-10"),
                None,
                None,
                "Reference reading",
                &["ref", "important"],
                Some("ref"),
                TaskKindPart::Ref,
            ),
            task(
                "2026/20261010.md",
                "DONE",
                Some("2026-10-09"),
                Some("2026-10-10"),
                None,
                None,
                "GTD walk link",
                &["gtd"],
                Some("gtd"),
                TaskKindPart::Task,
            ),
            task(
                "tasks.md",
                "CANCELLED",
                Some("2026-10-09"),
                None,
                Some("2026-10-10"),
                None,
                "Cancelled ref task",
                &["ref"],
                None,
                TaskKindPart::Ref,
            ),
            task(
                "tasks.md",
                "NON_TASK",
                Some("2026-10-10"),
                None,
                None,
                None,
                "Not a done event",
                &["ref"],
                None,
                TaskKindPart::Ref,
            ),
        ];
        index
            .parent_of
            .insert("child.md".to_string(), "Project.md".to_string());
        let metric = custom_metric(
            "label: Ref done\nkind: tasks\nevent: done\ntask_kind: ref\ntags_all: [important]\nin: [Project]\nunit: count",
            "ref_done",
        );
        // Use an archived row whose mapped source is under Project.
        index.tasks[0].source_path = "child/task.md".to_string();
        index
            .parent_of
            .insert("child/task.md".to_string(), "Project.md".to_string());
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(9), date(10), date(11)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.since, Some(date(10)));
        assert_eq!(result.values[0].quality, DataQuality::NotTracked);
        assert_eq!(result.values[1].value, Some(1));
        assert_eq!(result.values[1].parts["kind"]["ref"], 1);
        assert_eq!(result.values[1].parts["note"]["child/task.md"], 1);
        assert_eq!(result.values[2].value, Some(0));

        let dropped = evaluate_metric(
            &builtin("dropped"),
            &index,
            &[date(10)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(dropped.values[0].value, Some(1));

        let mut explicitly_tracked = builtin("done");
        explicitly_tracked.since = Some(date(9));
        let empty = evaluate_metric(
            &explicitly_tracked,
            &StatsIndex::default(),
            &[date(8), date(9)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(empty.values[0].quality, DataQuality::NotTracked);
        assert_eq!(empty.values[1].value, Some(0));
        assert_eq!(empty.values[1].quality, DataQuality::Ok);
    }

    #[test]
    fn checklist_intervals_deduplicate_chore_and_separate_met_from_missed() {
        let mut index = StatsIndex::default();
        index.tasks = vec![
            task(
                "2026/20261009.md",
                "TODO",
                Some("2026-10-09"),
                None,
                None,
                None,
                "Meditate [minutes:: 10] #gtd #pre ^one",
                &["gtd", "pre"],
                Some("one"),
                TaskKindPart::Task,
            ),
            task(
                "2026/20261010.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-11"),
                None,
                None,
                "  MEDITATE #GTD #PRE ^two",
                &["GTD", "PRE"],
                Some("two"),
                TaskKindPart::Task,
            ),
            task(
                "2026/20261010.md",
                "CANCELLED",
                Some("2026-10-10"),
                None,
                Some("2026-10-10"),
                None,
                "Meditate #gtd #pre ^three",
                &["gtd", "pre"],
                Some("three"),
                TaskKindPart::Task,
            ),
        ];
        let metric = builtin("habits");
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(8), date(9), date(10), date(11)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.since, Some(date(9)));
        assert_eq!(result.values[0].quality, DataQuality::NotTracked);
        assert_eq!(
            result.values[0].checklist_state,
            Some(ChecklistState::NotTracked)
        );
        assert_eq!(result.values[1].num, Some(0));
        assert_eq!(result.values[1].den, Some(1));
        assert_eq!(result.values[1].parts["missed"]["meditate"], 1);
        assert_eq!(
            result.values[1].checklist_state,
            Some(ChecklistState::Missed)
        );
        assert_eq!(result.values[2].num, Some(0));
        assert_eq!(result.values[2].den, Some(1));
        assert_eq!(
            result.values[2].checklist_state,
            Some(ChecklistState::Missed)
        );
        assert_eq!(result.values[3].num, Some(1));
        assert_eq!(result.values[3].den, Some(1));
        assert_eq!(result.values[3].parts["met"]["meditate"], 1);
        assert_eq!(result.values[3].checklist_state, Some(ChecklistState::Met));
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("cancelled"));

        let review = builtin("review_closed");
        let result = evaluate_metric(
            &review,
            &index,
            &[date(10), date(11)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.values[0].quality, DataQuality::Missing);
    }

    #[test]
    fn checklist_nothing_due_is_missing_and_future_schedule_is_not_due() {
        let mut index = StatsIndex::default();
        index.tasks.push(task(
            "2026/20261010.md",
            "TODO",
            Some("2026-10-10"),
            None,
            None,
            Some("2026-10-12"),
            "Review #gtd #pre",
            &["gtd", "pre"],
            None,
            TaskKindPart::Task,
        ));
        let metric = builtin("habits");
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(10), date(11)],
            date(11),
            None,
        )
        .unwrap();
        // The scheduled date is after today, so this is not yet tracking.
        assert_eq!(result.since, None);
        assert_eq!(result.values[0].quality, DataQuality::Missing);
        assert_eq!(
            result.values[0].checklist_state,
            Some(ChecklistState::Missing)
        );
        assert_eq!(
            result.values[1].reason.as_deref(),
            Some("no matching checklist instance has been recorded")
        );
    }

    #[test]
    fn field_values_are_typed_and_either_does_not_fallback_after_invalid_frontmatter(
    ) {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                frontmatter_fields: BTreeMap::from([(
                    "focus".to_string(),
                    "n/a".to_string(),
                )]),
                inline_fields: BTreeMap::from([(
                    "focus".to_string(),
                    "5".to_string(),
                )]),
                ..DailyNoteInputs::default()
            },
        );
        index.daily_notes.insert(
            date(11),
            DailyNoteInputs {
                path: "2026/20261011.md".to_string(),
                inline_fields: BTreeMap::from([(
                    "focus".to_string(),
                    "1h 30m".to_string(),
                )]),
                ..DailyNoteInputs::default()
            },
        );
        let metric = custom_metric(
            "label: Focus minutes\nkind: field\nfield: focus\nsource: either\nunit: minutes",
            "focus_minutes",
        );
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(9), date(10), date(11), date(12)],
            date(12),
            None,
        )
        .unwrap();
        assert_eq!(result.since, Some(date(10)));
        assert_eq!(result.values[0].quality, DataQuality::NotTracked);
        assert_eq!(result.values[1].quality, DataQuality::Missing);
        assert!(result.values[1]
            .reason
            .as_deref()
            .unwrap()
            .contains("invalid minutes"));
        assert_eq!(result.values[2].value, Some(90));
        assert_eq!(result.values[3].quality, DataQuality::Missing);

        assert_eq!(parse_field_value("-1", MetricUnit::Count), None);
        assert_eq!(parse_field_value("false", MetricUnit::Bool), Some(0));
        assert_eq!(parse_field_value("2h 05m", MetricUnit::Minutes), Some(125));
        assert_eq!(parse_field_value("2h 90m", MetricUnit::Minutes), None);
        assert_eq!(parse_minutes("90m"), Some(90));
        assert_eq!(parse_minutes("1h"), Some(60));
        assert_eq!(parse_minutes("90"), Some(90));
        assert_eq!(
            parse_minutes("9223372036854775808m"),
            None,
            "overflow is invalid, never 0"
        );
    }

    #[test]
    fn overnight_pomodoro_range_counts_its_minutes() {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![super::super::index::PomodoroSession {
                    name: Some("GTD".to_string()),
                    recorded_minutes: Some(180),
                    range_minutes: Some(180),
                    time_range: Some("2200-0100".to_string()),
                    line: 2,
                    links: Vec::new(),
                    clock: crate::native::capture::SessionClock::Worked {
                        minutes: 0,
                    },
                    stamp: crate::native::capture::ClockStamp::Keyed,
                    untracked: false,
                }],
                ..DailyNoteInputs::default()
            },
        );
        let metric = builtin("worked");
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, Some(180));
        assert_eq!(result.values[0].quality, DataQuality::Ok);
    }

    fn pomodoro_index(
        days: &[(u32, Vec<super::super::index::PomodoroSession>)],
    ) -> StatsIndex {
        let mut index = StatsIndex::default();
        for (day, sessions) in days {
            index.daily_notes.insert(
                date(*day),
                DailyNoteInputs {
                    path: format!("2026/202610{day:02}.md"),
                    has_pomodoros_heading: true,
                    closed_pomodoros: sessions.clone(),
                    ..DailyNoteInputs::default()
                },
            );
        }
        index
    }

    fn session(
        name: &str,
        recorded: Option<u32>,
        clock: crate::native::capture::SessionClock,
    ) -> super::super::index::PomodoroSession {
        let untracked = matches!(
            clock,
            crate::native::capture::SessionClock::OffClock { .. }
        );
        let stamp = match clock {
            crate::native::capture::SessionClock::Worked { .. } => {
                crate::native::capture::ClockStamp::Keyed
            }
            crate::native::capture::SessionClock::OffClock {
                stamped, ..
            } => {
                if stamped {
                    crate::native::capture::ClockStamp::Keyed
                } else {
                    crate::native::capture::ClockStamp::Bare
                }
            }
            crate::native::capture::SessionClock::Placeholder => {
                crate::native::capture::ClockStamp::Bare
            }
        };
        super::super::index::PomodoroSession {
            name: Some(name.to_string()),
            recorded_minutes: recorded,
            range_minutes: recorded,
            time_range: None,
            line: 1,
            links: Vec::new(),
            clock,
            stamp,
            untracked,
        }
    }

    fn eval_clock(
        metric: &MetricDef,
        index: &StatsIndex,
        dates: &[NaiveDate],
        today: NaiveDate,
        clock: StatsClock,
    ) -> MetricEvaluation {
        let homes = HomesEngine::new(index);
        let sources = load_theme_sources();
        evaluate_with_homes(
            metric, index, dates, today, None, &homes, clock, &sources,
        )
        .unwrap()
    }

    #[test]
    fn off_clock_sessions_are_excluded_from_worked_and_fill_off_clock() {
        let index = pomodoro_index(&[(
            10,
            vec![
                session(
                    "MEET",
                    Some(60),
                    crate::native::capture::SessionClock::OffClock {
                        minutes: 60,
                        stamped: false,
                    },
                ),
                session(
                    "BOB",
                    Some(25),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 25,
                    },
                ),
                session(
                    "OPEN",
                    None,
                    crate::native::capture::SessionClock::Placeholder,
                ),
            ],
        )]);
        let minutes = builtin("worked");
        let worked = eval_clock(
            &minutes,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
        );
        assert_eq!(worked.values[0].value, Some(25));
        assert_eq!(worked.values[0].off_clock, Some(60));
        assert!(worked.values[0].off_clock_parts.is_empty());
        assert_eq!(worked.values[0].quality, DataQuality::Ok);

        let off = eval_clock(
            &minutes,
            &index,
            &[date(10)],
            date(11),
            StatsClock::OffClock,
        );
        assert_eq!(off.values[0].value, Some(60));
        assert_eq!(off.values[0].off_clock, None);
        assert!(off.values[0].off_clock_parts.is_empty());
        assert_eq!(off.values[0].parts["theme"]["MEET"], 60);

        let total = eval_clock(
            &minutes,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Total,
        );
        assert_eq!(total.values[0].value, Some(85));
        assert_eq!(total.values[0].off_clock, Some(60));
        assert_eq!(total.values[0].off_clock_parts["theme"]["MEET"], 60);
        assert_eq!(total.values[0].parts["theme"]["BOB"], 25);

        let counts = builtin("sessions");
        let count_worked = eval_clock(
            &counts,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
        );
        assert_eq!(count_worked.values[0].value, Some(1));
        assert_eq!(count_worked.values[0].off_clock, Some(1));

        let count_off = eval_clock(
            &counts,
            &index,
            &[date(10)],
            date(11),
            StatsClock::OffClock,
        );
        assert_eq!(count_off.values[0].value, Some(1));
        assert_eq!(count_off.values[0].off_clock, None);

        let count_total = eval_clock(
            &counts,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Total,
        );
        assert_eq!(count_total.values[0].value, Some(2));
        assert_eq!(count_total.values[0].off_clock, Some(1));
    }

    #[test]
    fn pomodoro_values_record_the_clock_they_were_measured_on() {
        let index = pomodoro_index(&[(
            10,
            vec![
                session(
                    "MEET",
                    Some(60),
                    crate::native::capture::SessionClock::OffClock {
                        minutes: 60,
                        stamped: true,
                    },
                ),
                session(
                    "BOB",
                    Some(25),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 25,
                    },
                ),
            ],
        )]);
        for id in ["worked", "sessions"] {
            let metric = builtin(id);
            for clock in StatsClock::ALL {
                let evaluation =
                    eval_clock(&metric, &index, &[date(10)], date(11), clock);
                assert_eq!(
                    evaluation.values[0].clock,
                    Some(clock),
                    "{id} on {clock:?}"
                );
            }
        }
        // Total pairs the value with exactly its off-clock side.
        let total = eval_clock(
            &builtin("worked"),
            &index,
            &[date(10)],
            date(11),
            StatsClock::Total,
        );
        let day = &total.values[0];
        assert_eq!(day.value, Some(85));
        assert_eq!(day.off_clock, Some(60));
        for (dimension, entries) in &day.off_clock_parts {
            for (key, off) in entries {
                assert!(
                    *off <= day.parts[dimension][key],
                    "{dimension}/{key} off-clock stays within its part"
                );
            }
        }
        // Other metric kinds never claim a clock.
        let done = eval_clock(
            &builtin("done"),
            &index,
            &[date(10)],
            date(11),
            StatsClock::Total,
        );
        assert!(done.values.iter().all(|value| value.clock.is_none()));
    }

    #[test]
    fn off_clock_and_total_are_not_tracked_before_adoption_or_without_it() {
        let adopted = pomodoro_index(&[
            (
                8,
                vec![session(
                    "BOB",
                    Some(25),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 25,
                    },
                )],
            ),
            (
                10,
                vec![session(
                    "MEET",
                    Some(60),
                    crate::native::capture::SessionClock::OffClock {
                        minutes: 60,
                        stamped: false,
                    },
                )],
            ),
        ]);
        let metric = builtin("worked");
        let off = eval_clock(
            &metric,
            &adopted,
            &[date(8), date(9), date(10)],
            date(11),
            StatsClock::OffClock,
        );
        assert_eq!(off.since, Some(date(10)));
        assert_eq!(off.values[0].quality, DataQuality::NotTracked);
        assert_eq!(off.values[0].off_clock, None);
        assert_eq!(off.values[1].quality, DataQuality::NotTracked);
        assert_eq!(off.values[2].value, Some(60));

        let total = eval_clock(
            &metric,
            &adopted,
            &[date(8), date(10)],
            date(11),
            StatsClock::Total,
        );
        assert_eq!(total.since, Some(date(10)));
        assert_eq!(total.values[0].quality, DataQuality::NotTracked);
        assert_eq!(total.values[1].value, Some(60));
        assert_eq!(total.values[1].off_clock, Some(60));

        let worked = eval_clock(
            &metric,
            &adopted,
            &[date(8), date(10)],
            date(11),
            StatsClock::Worked,
        );
        assert_eq!(worked.since, Some(date(8)));
        assert_eq!(worked.values[0].value, Some(25));
        assert_eq!(worked.values[1].value, Some(0));
        assert_eq!(worked.values[1].off_clock, Some(60));

        let none = pomodoro_index(&[(
            10,
            vec![session(
                "BOB",
                Some(25),
                crate::native::capture::SessionClock::Worked { minutes: 25 },
            )],
        )]);
        let missing = eval_clock(
            &metric,
            &none,
            &[date(10)],
            date(11),
            StatsClock::OffClock,
        );
        assert_eq!(missing.since, None);
        assert_eq!(missing.values[0].quality, DataQuality::NotTracked);
        assert_eq!(missing.values[0].value, None);
        assert_eq!(missing.values[0].off_clock, None);
    }

    #[test]
    fn path_qualified_in_does_not_match_a_same_basename_elsewhere() {
        use std::path::PathBuf;
        let mut index = StatsIndex::default();
        index.note_index = crate::native::vault_links::NoteIndex::from_paths([
            PathBuf::from("projects/foo.md"),
            PathBuf::from("archive/foo.md"),
        ]);
        index.tasks = vec![
            task(
                "projects/foo.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Project work",
                &[],
                None,
                TaskKindPart::Task,
            ),
            task(
                "archive/foo.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Archived twin",
                &[],
                None,
                TaskKindPart::Task,
            ),
        ];
        let qualified = custom_metric(
            "label: In project\nkind: tasks\nevent: done\nin: [projects/foo]\nunit: count",
            "in_project",
        );
        let result =
            evaluate_metric(&qualified, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, Some(1));
        assert_eq!(result.values[0].parts["note"]["projects/foo.md"], 1);

        let bare = custom_metric(
            "label: Bare foo\nkind: tasks\nevent: done\nin: [foo]\nunit: count",
            "bare_foo",
        );
        let result =
            evaluate_metric(&bare, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, Some(2));
    }

    #[test]
    fn task_in_filter_follows_root_field_residence_chain() {
        use std::path::PathBuf;
        let mut index = StatsIndex::default();
        index.note_index = crate::native::vault_links::NoteIndex::from_paths([
            PathBuf::from("dev.md"),
            PathBuf::from("sase.md"),
            PathBuf::from("inbox.md"),
        ]);
        index.buffers = vec![
            (
                "dev.md".into(),
                "---\ntype: [[area]]\ncolor: blue\n---\n".into(),
            ),
            (
                "sase.md".into(),
                "---\ntype: [[project]]\nparent: [[dev]]\n---\n".into(),
            ),
            (
                "inbox.md".into(),
                "---\ntype: [[area]]\ncolor: aqua\n---\n\n- [x] #task Rooted [root:: sase] [completion:: 2026-10-10] ^t\n".into(),
            ),
        ];
        let mut rooted = task(
            "inbox.md",
            "DONE",
            Some("2026-10-10"),
            Some("2026-10-10"),
            None,
            None,
            "Rooted",
            &[],
            Some("t"),
            TaskKindPart::Task,
        );
        rooted.line_number = 6;
        rooted.line =
            "- [x] #task Rooted [root:: sase] [completion:: 2026-10-10] ^t"
                .to_string();
        index.tasks = vec![rooted];

        let in_sase = custom_metric(
            "label: In sase\nkind: tasks\nevent: done\nin: [sase]\nunit: count",
            "in_sase",
        );
        let result =
            evaluate_metric(&in_sase, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, Some(1));
        assert_eq!(result.values[0].parts["root_parent"]["sase.md"], 1);
        assert_eq!(result.values[0].parts["note"]["inbox.md"], 1);

        let in_inbox = custom_metric(
            "label: In inbox\nkind: tasks\nevent: done\nin: [inbox]\nunit: count",
            "in_inbox",
        );
        let result =
            evaluate_metric(&in_inbox, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, None);
    }

    #[test]
    fn recurring_modes_and_prj_kind_are_honored() {
        let mut index = StatsIndex::default();
        let mut recurring = task(
            "tasks.md",
            "DONE",
            Some("2026-10-10"),
            Some("2026-10-10"),
            None,
            None,
            "Weekly",
            &[],
            None,
            TaskKindPart::Task,
        );
        recurring.recurring = true;
        index.tasks = vec![
            recurring,
            task(
                "tasks.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "One-shot project",
                &[],
                Some("prj"),
                TaskKindPart::Prj,
            ),
        ];
        let only = custom_metric(
            "label: Recurring only\nkind: tasks\nevent: done\nrecurring: only\nunit: count",
            "recurring_only",
        );
        let include = custom_metric(
            "label: Recurring include\nkind: tasks\nevent: done\nrecurring: include\nunit: count",
            "recurring_include",
        );
        let prj = custom_metric(
            "label: Prj done\nkind: tasks\nevent: done\ntask_kind: prj\nunit: count",
            "prj_done",
        );
        assert_eq!(
            evaluate_metric(&only, &index, &[date(10)], date(11), None)
                .unwrap()
                .values[0]
                .value,
            Some(1)
        );
        assert_eq!(
            evaluate_metric(&include, &index, &[date(10)], date(11), None)
                .unwrap()
                .values[0]
                .value,
            Some(2)
        );
        let prj_result =
            evaluate_metric(&prj, &index, &[date(10)], date(11), None).unwrap();
        assert_eq!(prj_result.values[0].value, Some(1));
        assert_eq!(prj_result.values[0].parts["kind"]["prj"], 1);
    }

    #[test]
    fn checklist_reads_archive_rows_and_requires_done_plus_completion() {
        let mut index = StatsIndex::default();
        let mut late = task(
            "done/gtd_daily_done.md",
            "DONE",
            Some("2026-10-09"),
            Some("2026-10-10"),
            None,
            Some("2026-10-09"),
            "Meditate #gtd #pre",
            &["gtd", "pre"],
            None,
            TaskKindPart::Task,
        );
        late.recurring = true;
        let mut reopened = task(
            "gtd_daily.md",
            "TODO",
            Some("2026-10-10"),
            Some("2026-10-10"),
            None,
            Some("2026-10-10"),
            "Journal #gtd #pre",
            &["gtd", "pre"],
            None,
            TaskKindPart::Task,
        );
        reopened.recurring = true;
        index.tasks = vec![late, reopened];
        let metric = builtin("habits");
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(9), date(10)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.values[0].num, Some(0));
        assert_eq!(result.values[0].den, Some(1));
        assert_eq!(result.values[1].num, Some(1));
        assert_eq!(result.values[1].den, Some(2));
        assert_eq!(result.values[1].parts["met"]["meditate"], 1);
        assert_eq!(result.values[1].parts["missed"]["journal"], 1);
    }

    #[test]
    fn checklist_early_completion_uses_the_completion_day() {
        let mut index = StatsIndex::default();
        index.tasks.push(task(
            "gtd_daily.md",
            "DONE",
            Some("2026-10-10"),
            Some("2026-10-09"),
            None,
            Some("2026-10-10"),
            "Meditate #gtd #pre",
            &["gtd", "pre"],
            None,
            TaskKindPart::Task,
        ));
        let metric = builtin("habits");
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(9), date(10)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.since, Some(date(9)));
        assert_eq!(result.values[0].num, Some(1));
        assert_eq!(result.values[0].den, Some(1));
        assert_eq!(result.values[0].checklist_state, Some(ChecklistState::Met));
        assert_eq!(result.values[1].quality, DataQuality::Missing);
        assert_eq!(result.values[1].reason.as_deref(), Some("nothing due"));
        assert_eq!(
            result.values[1].checklist_state,
            Some(ChecklistState::NotDue)
        );
    }

    #[test]
    fn checklist_tag_prefixes_do_not_match() {
        let mut index = StatsIndex::default();
        index.tasks = vec![
            task(
                "gtd_daily.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Lookalike #gtdx #pre",
                &["gtdx", "pre"],
                None,
                TaskKindPart::Task,
            ),
            task(
                "gtd_daily.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Nested #gtd/pre",
                &["gtd/pre"],
                None,
                TaskKindPart::Task,
            ),
        ];
        let metric = builtin("habits");
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.since, None);
        assert_eq!(result.values[0].quality, DataQuality::Missing);
    }

    #[test]
    fn explicit_since_earlier_than_first_input_is_tracked() {
        let mut index = StatsIndex::default();
        index.tasks.push(task(
            "gtd_daily.md",
            "DONE",
            Some("2026-10-10"),
            Some("2026-10-10"),
            None,
            None,
            "Meditate #gtd #pre",
            &["gtd", "pre"],
            None,
            TaskKindPart::Task,
        ));
        let mut metric = builtin("habits");
        metric.since = Some(date(9));
        let result = evaluate_metric(
            &metric,
            &index,
            &[date(8), date(9), date(10)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.since, Some(date(9)));
        assert_eq!(result.values[0].quality, DataQuality::NotTracked);
        assert_eq!(result.values[1].quality, DataQuality::Missing);
        assert_eq!(result.values[1].reason.as_deref(), Some("nothing due"));
        assert_eq!(result.values[2].num, Some(1));
    }

    #[test]
    fn global_since_does_not_fabricate_a_start() {
        let metric = builtin("done");
        let result = evaluate_metric(
            &metric,
            &StatsIndex::default(),
            &[date(10)],
            date(11),
            Some(date(1)),
        )
        .unwrap();
        assert_eq!(result.since, None);
        assert_eq!(result.values[0].quality, DataQuality::Missing);
    }

    #[test]
    fn non_canonical_daily_gtd_row_is_not_excluded() {
        let mut index = StatsIndex::default();
        index.tasks = vec![
            task(
                "02026/20261010.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Lookalike gtd",
                &[],
                Some("gtd"),
                TaskKindPart::Task,
            ),
            task(
                "2026/20261010.md",
                "DONE",
                Some("2026-10-10"),
                Some("2026-10-10"),
                None,
                None,
                "Real daily gtd",
                &[],
                Some("gtd"),
                TaskKindPart::Task,
            ),
        ];
        let result = evaluate_metric(
            &builtin("done"),
            &index,
            &[date(10)],
            date(11),
            None,
        )
        .unwrap();
        assert_eq!(result.values[0].value, Some(1));
    }

    #[test]
    fn field_bracket_values_evaluate_as_minutes() {
        let mut index = StatsIndex::default();
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                inline_fields: BTreeMap::from([(
                    "focus".to_string(),
                    "90m".to_string(),
                )]),
                ..DailyNoteInputs::default()
            },
        );
        let metric = custom_metric(
            "label: Focus\nkind: field\nfield: focus\nsource: inline\nunit: minutes",
            "focus",
        );
        let result =
            evaluate_metric(&metric, &index, &[date(10)], date(11), None)
                .unwrap();
        assert_eq!(result.values[0].value, Some(90));
    }

    fn vocab_sources(names: &[&str]) -> ThemeSources {
        use std::collections::BTreeSet;

        use crate::native::config::{ConfiguredTheme, ThemesConfig};
        use crate::native::plan_budget::normalize_component;
        ThemeSources {
            exempt: BTreeSet::new(),
            inventory: BTreeSet::new(),
            themes: Some(ThemesConfig {
                entries: names
                    .iter()
                    .map(|name| ConfiguredTheme {
                        key: normalize_component(name),
                        name: (*name).to_string(),
                        color: None,
                    })
                    .collect(),
            }),
            warning: None,
            questions_warning: None,
        }
    }

    fn no_vocab_sources() -> ThemeSources {
        use std::collections::BTreeSet;
        ThemeSources {
            exempt: BTreeSet::new(),
            inventory: BTreeSet::from(["later".to_string()]),
            themes: None,
            warning: None,
            questions_warning: None,
        }
    }

    fn eval_with_sources(
        metric: &MetricDef,
        index: &StatsIndex,
        dates: &[NaiveDate],
        today: NaiveDate,
        clock: StatsClock,
        sources: &ThemeSources,
    ) -> MetricEvaluation {
        let homes = HomesEngine::new(index);
        evaluate_with_homes(
            metric, index, dates, today, None, &homes, clock, sources,
        )
        .unwrap()
    }

    fn task_type_total(value: &DailyValue) -> i64 {
        value
            .parts
            .get("task_type")
            .map(|parts| parts.values().sum())
            .unwrap_or(0)
    }

    fn root_parent_total(value: &DailyValue) -> i64 {
        value
            .parts
            .get("root_parent")
            .map(|parts| parts.values().sum())
            .unwrap_or(0)
    }

    #[test]
    fn task_type_gives_labelled_minutes_to_the_configured_type() {
        let index = pomodoro_index(&[(
            10,
            vec![session(
                "BUILD + SASE",
                Some(30),
                crate::native::capture::SessionClock::Worked { minutes: 30 },
            )],
        )]);
        let metric = builtin("worked");
        let sources = vocab_sources(&["BUILD"]);
        let result = eval_with_sources(
            &metric,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        let value = &result.values[0];
        assert_eq!(value.value, Some(30));
        assert_eq!(value.parts["task_type"]["build"], 30);
        assert_eq!(task_type_total(value), 30);
    }

    #[test]
    fn task_type_splits_odd_minutes_with_remainder_on_first_key() {
        let index = pomodoro_index(&[(
            10,
            vec![session(
                "BUILD + FIX",
                Some(25),
                crate::native::capture::SessionClock::Worked { minutes: 25 },
            )],
        )]);
        let metric = builtin("worked");
        let sources = vocab_sources(&["BUILD", "FIX"]);
        let result = eval_with_sources(
            &metric,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        let value = &result.values[0];
        assert_eq!(value.value, Some(25));
        assert_eq!(value.parts["task_type"]["build"], 13);
        assert_eq!(value.parts["task_type"]["fix"], 12);
    }

    #[test]
    fn task_type_buckets_unnamed_and_label_only_sessions() {
        let sources = vocab_sources(&["BUILD", "FIX"]);
        let metric = builtin("worked");
        let unnamed = pomodoro_index(&[(
            10,
            vec![super::super::index::PomodoroSession {
                name: None,
                recorded_minutes: Some(20),
                range_minutes: Some(20),
                time_range: None,
                line: 1,
                links: Vec::new(),
                clock: crate::native::capture::SessionClock::Worked {
                    minutes: 20,
                },
                stamp: crate::native::capture::ClockStamp::Keyed,
                untracked: false,
            }],
        )]);
        let result = eval_with_sources(
            &metric,
            &unnamed,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        assert_eq!(result.values[0].parts["task_type"]["@unnamed"], 20);

        let label_only = pomodoro_index(&[(
            10,
            vec![session(
                "SHIT + REMOTE",
                Some(20),
                crate::native::capture::SessionClock::Worked { minutes: 20 },
            )],
        )]);
        let result = eval_with_sources(
            &metric,
            &label_only,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        assert_eq!(result.values[0].parts["task_type"]["@other_names"], 20);
    }

    #[test]
    fn task_type_without_vocabulary_counts_every_non_inventory_component() {
        let sources = no_vocab_sources();
        let metric = builtin("worked");
        let index = pomodoro_index(&[(
            10,
            vec![
                session(
                    "BUILD + LATER",
                    Some(30),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 30,
                    },
                ),
                session(
                    "FOO + BAR",
                    Some(20),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 20,
                    },
                ),
            ],
        )]);
        let result = eval_with_sources(
            &metric,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        let value = &result.values[0];
        assert_eq!(value.value, Some(50));
        // LATER is an inventory label, so BUILD keeps the whole session.
        assert_eq!(value.parts["task_type"]["build"], 30);
        assert_eq!(value.parts["task_type"]["foo"], 10);
        assert_eq!(value.parts["task_type"]["bar"], 10);
    }

    #[test]
    fn task_type_sums_to_the_point_total_on_every_clock() {
        let index = pomodoro_index(&[(
            10,
            vec![
                session(
                    "BUILD + FIX",
                    Some(25),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 25,
                    },
                ),
                session(
                    "MEET",
                    Some(60),
                    crate::native::capture::SessionClock::OffClock {
                        minutes: 60,
                        stamped: false,
                    },
                ),
            ],
        )]);
        let metric = builtin("worked");
        let sources = vocab_sources(&["BUILD", "FIX", "MEET"]);
        for clock in
            [StatsClock::Worked, StatsClock::OffClock, StatsClock::Total]
        {
            let result = eval_with_sources(
                &metric,
                &index,
                &[date(10)],
                date(11),
                clock,
                &sources,
            );
            let value = &result.values[0];
            let expected = value.value.unwrap_or(0);
            assert_eq!(task_type_total(value), expected, "{clock:?}");
            assert_eq!(root_parent_total(value), expected, "{clock:?}");
        }
    }

    #[test]
    fn task_type_count_mode_counts_the_first_type_key() {
        let index = pomodoro_index(&[(
            10,
            vec![
                session(
                    "BUILD + FIX",
                    Some(10),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 10,
                    },
                ),
                session(
                    "SHIT + REMOTE",
                    Some(10),
                    crate::native::capture::SessionClock::Worked {
                        minutes: 10,
                    },
                ),
            ],
        )]);
        let metric = builtin("sessions");
        let sources = vocab_sources(&["BUILD", "FIX"]);
        let result = eval_with_sources(
            &metric,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        let value = &result.values[0];
        assert_eq!(value.value, Some(2));
        assert_eq!(value.parts["task_type"]["build"], 1);
        assert_eq!(value.parts["task_type"]["@other_names"], 1);
    }

    #[test]
    fn task_type_in_filtered_metric_sums_to_its_own_total() {
        use std::path::PathBuf;
        let mut index = StatsIndex::default();
        index.note_index = crate::native::vault_links::NoteIndex::from_paths([
            PathBuf::from("gtd.md"),
            PathBuf::from("gtd_daily.md"),
            PathBuf::from("2026/20261010.md"),
        ]);
        index.buffers = vec![
            (
                "gtd.md".to_string(),
                "---\ntype: [[area]]\ncolor: orange\n---\n".to_string(),
            ),
            (
                "gtd_daily.md".to_string(),
                "---\ntype: [[area]]\nparent: [[gtd]]\n---\n".to_string(),
            ),
            (
                "2026/20261010.md".to_string(),
                "# 2026-10-10\n\n- [ ] #task [[gtd_daily]] [root:: gtd_daily] [created:: 2026-10-10] ^gtd\n".to_string(),
            ),
        ];
        index.daily_notes.insert(
            date(10),
            DailyNoteInputs {
                path: "2026/20261010.md".to_string(),
                has_pomodoros_heading: true,
                closed_pomodoros: vec![
                    super::super::index::PomodoroSession {
                        name: Some("BUILD + FIX".to_string()),
                        recorded_minutes: Some(30),
                        range_minutes: Some(30),
                        time_range: Some("0800-0830".to_string()),
                        line: 2,
                        links: Vec::new(),
                        clock: crate::native::capture::SessionClock::Worked {
                            minutes: 0,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: false,
                    },
                    super::super::index::PomodoroSession {
                        name: Some("BUILD + FIX".to_string()),
                        recorded_minutes: Some(30),
                        range_minutes: Some(30),
                        time_range: Some("0900-0930".to_string()),
                        line: 3,
                        links: vec![
                            crate::native::pomodoro_homes::SessionLink {
                                target: "2026/20261010".to_string(),
                                block_id: "gtd".to_string(),
                                line: 4,
                                embedded: false,
                            },
                        ],
                        clock: crate::native::capture::SessionClock::Worked {
                            minutes: 0,
                        },
                        stamp: crate::native::capture::ClockStamp::Keyed,
                        untracked: false,
                    },
                ],
                ..DailyNoteInputs::default()
            },
        );
        let metric = custom_metric(
            "label: Gtd only\nkind: pomodoro\nmeasure: minutes\nin: [gtd_daily]\nunit: minutes",
            "gtd_only",
        );
        let sources = vocab_sources(&["BUILD", "FIX"]);
        let result = eval_with_sources(
            &metric,
            &index,
            &[date(10)],
            date(11),
            StatsClock::Worked,
            &sources,
        );
        let value = &result.values[0];
        // Only the linked session counts; its 30 minutes split evenly.
        assert_eq!(value.value, Some(30));
        assert_eq!(value.parts["task_type"]["build"], 15);
        assert_eq!(value.parts["task_type"]["fix"], 15);
        assert_eq!(task_type_total(value), 30);
    }
}
