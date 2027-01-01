//! Candidate discovery: open tasks in routable notes plus the closed window.

use std::{
    collections::{BTreeSet, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Duration, Local, NaiveDate};

#[cfg(test)]
use super::super::task_link_marks::picker::current_agents_config;
use super::super::{
    capture_active_tasks, capture_link_tasks, capture_targets, capture_tasks,
    collect_done, env as bob_env,
    idea_notes::{self, Parking},
    is_always_excluded_note_directory_name,
    note_tasks::{self, TaskStatusType},
    ref_tasks, task_complete, task_fields, task_instants,
    task_link_marks::TaskAgentFacts,
    task_status_hooks,
};
use super::{
    tokenize::{self, Token},
    ExcludedTask,
};

/// Test-only vault-keyed count of note bodies this scanner opens directly
/// instead of taking from the warm vault snapshot. Open inbox/area/project
/// bodies come from the lean scan's snapshot; archive bodies in the closed
/// window are still opened once per call.
#[cfg(test)]
pub(crate) struct RelatedBodyOpenCounter(
    std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, usize>>,
);

#[cfg(test)]
impl RelatedBodyOpenCounter {
    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new(std::collections::BTreeMap::new()))
    }

    pub(crate) fn bump(&self, vault: &Path) {
        let mut map = self.0.lock().unwrap_or_else(|error| error.into_inner());
        *map.entry(vault.to_path_buf()).or_insert(0) += 1;
    }

    pub(crate) fn get(&self, vault: &Path) -> usize {
        let map = self.0.lock().unwrap_or_else(|error| error.into_inner());
        map.get(vault).copied().unwrap_or(0)
    }

    pub(crate) fn reset(&self, vault: &Path) {
        let mut map = self.0.lock().unwrap_or_else(|error| error.into_inner());
        map.remove(vault);
    }
}

#[cfg(test)]
pub(crate) static RELATED_BODY_OPENS: RelatedBodyOpenCounter =
    RelatedBodyOpenCounter::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CandidateKind {
    Task,
    Project,
    Reading,
}

impl CandidateKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Project => "project",
            Self::Reading => "reading",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClosedInfo {
    pub(super) status: ClosedStatus,
    pub(super) date: NaiveDate,
    pub(super) days_ago: i64,
    /// The valid `closed_at` minute on `date`, when Bob witnessed the
    /// close (`docs/task-instants.md`).
    pub(super) at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClosedStatus {
    Done,
    Canceled,
}

impl ClosedStatus {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub(super) key: String,
    pub(super) title: String,
    pub(super) tokens: Vec<Token>,
    pub(super) kind: CandidateKind,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) status_type: &'static str,
    pub(super) status_type_enum: TaskStatusType,
    pub(super) closed: Option<ClosedInfo>,
    pub(super) route: String,
    pub(super) locator: String,
    pub(super) note_path: String,
    /// The note a parked task's replacements name (`docs/idea-notes.md`).
    /// `None` for a task in any other note.
    pub(super) typed_note: Option<PathBuf>,
    pub(super) target: PathBuf,
    pub(super) line: usize,
    pub(super) task_ref: String,
    pub(super) block_id: Option<String>,
    pub(super) block_id_suggestions: Vec<String>,
    pub(super) created: Option<NaiveDate>,
    pub(super) open: bool,
    pub(super) agent: TaskAgentFacts,
}

impl Candidate {
    /// The note a `note:id` replacement names.
    pub(super) fn replacement_note(&self) -> &Path {
        self.typed_note
            .as_deref()
            .unwrap_or(Path::new(&self.note_path))
    }

    /// The `@route+id` that files a note on this task.
    pub(super) fn parent_replacement(&self, id: &str) -> String {
        match &self.typed_note {
            Some(note) => format!("@{}+{id}", idea_notes::route_of(note)),
            None => format!("@{}+{id}", self.route),
        }
    }

    pub(super) fn kind_name(&self) -> &'static str {
        self.kind.as_str()
    }
}

pub(super) struct Discovery {
    pub(super) candidates: Vec<Candidate>,
    /// Tasks the caller asked to leave out, for a draft that names one.
    pub(super) excluded: Vec<Candidate>,
    pub(super) warnings: Vec<String>,
    pub(super) global_filter: String,
    /// `(alias, exact routable path)` pairs from the capture route catalog.
    pub(super) route_aliases: Vec<(String, String)>,
}

#[cfg(test)]
pub(super) fn discover(bob_dir: &Path, days: u32) -> Discovery {
    discover_in(bob_dir, days, &current_agents_config().folder, &[])
}

pub(super) fn discover_in(
    bob_dir: &Path,
    days: u32,
    agents_folder: &str,
    exclude: &[ExcludedTask],
) -> Discovery {
    let today = bob_env::current_datetime().date();
    let earliest = today - Duration::days(i64::from(days));
    let mut warnings = Vec::new();
    // The lean inventory never builds the album registry or the record
    // catalog and never lists record or notebook targets, so no record,
    // notebook, or `done/` body can be opened for the open-task pass.
    let (report, snapshot) =
        capture_targets::scan_task_bearing_targets(bob_dir);
    for issue in &report.issues {
        warnings.push(capture_active_tasks::bounded_warning(issue.display()));
    }
    let settings = note_tasks::read_settings(bob_dir);
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let mut excluded = Vec::new();
    let parking = Parking::in_snapshot(&snapshot, |note| {
        snapshot
            .contents(note)
            .map(collect_done::block_ids_in_markdown)
            .unwrap_or_default()
    });

    for target in &report.targets {
        if matches!(
            target.kind,
            capture_targets::CaptureTargetKind::Record
                | capture_targets::CaptureTargetKind::Notebook
        ) {
            continue;
        }
        let relative = &target.relative_path;
        let path = bob_dir.join(relative);
        if let Some(contents) = snapshot.contents(Path::new(relative)) {
            collect_from_note(
                relative,
                &path,
                contents,
                &parking.partner_ids(Path::new(relative)),
                &target.route,
                &target.route,
                &settings,
                agents_folder,
                today,
                earliest,
                true,
                exclude,
                &mut seen,
                &mut candidates,
                &mut excluded,
                &mut warnings,
            );
            for idea_note in parking.listed_under(Path::new(relative)) {
                let Some(contents) = snapshot.contents(idea_note) else {
                    continue;
                };
                let (from, left_out) = (candidates.len(), excluded.len());
                collect_from_note(
                    &idea_notes::display(idea_note),
                    &bob_dir.join(idea_note),
                    contents,
                    &parking.partner_ids(idea_note),
                    &target.route,
                    &target.route,
                    &settings,
                    agents_folder,
                    today,
                    earliest,
                    true,
                    exclude,
                    &mut seen,
                    &mut candidates,
                    &mut excluded,
                    &mut warnings,
                );
                for parked in candidates[from..]
                    .iter_mut()
                    .chain(&mut excluded[left_out..])
                {
                    parked.typed_note = Some(
                        parking
                            .typed_note(idea_note, parked.block_id.as_deref())
                            .to_path_buf(),
                    );
                }
            }
            continue;
        }
        #[cfg(test)]
        RELATED_BODY_OPENS.bump(bob_dir);
        match fs::read_to_string(&path) {
            Ok(contents) => collect_from_note(
                relative,
                &path,
                &contents,
                &BTreeSet::new(),
                &target.route,
                &target.route,
                &settings,
                agents_folder,
                today,
                earliest,
                true,
                exclude,
                &mut seen,
                &mut candidates,
                &mut excluded,
                &mut warnings,
            ),
            Err(error)
                if target.kind == capture_targets::CaptureTargetKind::Inbox
                    && error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => warnings.push(capture_active_tasks::bounded_warning(
                format!("failed to read {relative}: {error}"),
            )),
        }
    }

    collect_from_archives(
        bob_dir,
        &settings,
        agents_folder,
        today,
        earliest,
        &report,
        exclude,
        &mut seen,
        &mut candidates,
        &mut excluded,
        &mut warnings,
    );

    let route_aliases = report
        .targets
        .iter()
        .flat_map(|target| {
            target.project_name_aliases.iter().map(|alias| {
                (alias.to_ascii_lowercase(), target.relative_path.clone())
            })
        })
        .collect();

    Discovery {
        candidates,
        excluded,
        warnings,
        global_filter: settings.global_filter.clone(),
        route_aliases,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_from_note(
    relative: &str,
    absolute: &Path,
    contents: &str,
    partner_ids: &BTreeSet<String>,
    route: &str,
    locator: &str,
    settings: &note_tasks::NoteTaskSettings,
    agents_folder: &str,
    today: NaiveDate,
    earliest: NaiveDate,
    include_open: bool,
    exclude: &[ExcludedTask],
    seen: &mut HashSet<String>,
    candidates: &mut Vec<Candidate>,
    excluded: &mut Vec<Candidate>,
    _warnings: &mut Vec<String>,
) {
    if task_status_hooks::canonical_daily_date(Path::new(relative)).is_some() {
        return;
    }
    let scan = note_tasks::scan(contents, settings);
    let used_ids = scan
        .tasks()
        .iter()
        .filter_map(|task| task.block_id.clone())
        .chain(partner_ids.iter().cloned())
        .collect::<Vec<_>>();
    let lines: Vec<&str> = contents.lines().collect();
    let left_out = exclude
        .iter()
        .filter_map(|task| task.line_index(relative, &scan))
        .collect::<Vec<_>>();
    for task in scan.tasks() {
        let raw = lines.get(task.line_index).copied().unwrap_or("");
        if is_gtd_checklist(raw) {
            continue;
        }
        let open = task.status_type.is_open()
            && capture_link_tasks::is_linkable_status(task.status_symbol);
        if open && !include_open {
            continue;
        }
        let closed = if open {
            None
        } else {
            if !task.status_type.is_terminal() {
                continue;
            }
            if task_complete::is_recurring_task_line(raw) {
                continue;
            }
            let Some(closed) = closed_info(
                raw,
                task.status_symbol,
                task.status_type,
                today,
                earliest,
            ) else {
                continue;
            };
            Some(closed)
        };
        let title = tokenize::display_title_in(
            &task.description,
            &settings.global_filter,
            task.block_id.as_deref(),
            agents_folder,
        );
        let block_id_suggestions = if task.block_id.is_none() {
            super::super::capture_block_ids::suggest_ids(&title, '^', &used_ids)
        } else {
            Vec::new()
        };
        let key =
            candidate_key(relative, task.block_id.as_deref(), &task.digest);
        // Identical rows without an ID share a key. Leaving one out must
        // not hide its twin, which is still a duplicate.
        let is_left_out = left_out.contains(&task.line_index);
        if !is_left_out && !seen.insert(key.clone()) {
            continue;
        }
        let agent = if open {
            TaskAgentFacts::from_line(
                raw,
                scan.sase_block(task.line_index),
                agents_folder,
            )
        } else {
            TaskAgentFacts::default()
        };
        let rows = if is_left_out {
            &mut *excluded
        } else {
            &mut *candidates
        };
        rows.push(Candidate {
            key,
            tokens: tokenize::tokenize(&title),
            title,
            kind: candidate_kind(task),
            status_symbol: task.status_symbol,
            status_name: task.status_name.clone(),
            status_type: capture_tasks::status_type_label(task.status_type),
            status_type_enum: task.status_type,
            closed,
            route: route.to_string(),
            locator: locator.to_string(),
            note_path: relative.to_string(),
            typed_note: None,
            target: absolute.to_path_buf(),
            line: task.line_index + 1,
            task_ref: task.task_ref(),
            block_id: task.block_id.clone(),
            block_id_suggestions,
            created: created_date(raw),
            open,
            agent,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_from_archives(
    bob_dir: &Path,
    settings: &note_tasks::NoteTaskSettings,
    agents_folder: &str,
    today: NaiveDate,
    earliest: NaiveDate,
    report: &capture_targets::CaptureTargetsReport,
    exclude: &[ExcludedTask],
    seen: &mut HashSet<String>,
    candidates: &mut Vec<Candidate>,
    excluded: &mut Vec<Candidate>,
    warnings: &mut Vec<String>,
) {
    let pairs = match collect_done::ArchivePairIndex::read_vault_cached(bob_dir)
    {
        Ok(pairs) => pairs,
        Err(error) => {
            warnings.push(capture_active_tasks::bounded_warning(format!(
                "could not resolve done archive sources: {error}"
            )));
            return;
        }
    };
    let routes: Vec<(String, String)> = report
        .targets
        .iter()
        .map(|target| (target.relative_path.clone(), target.route.clone()))
        .collect();
    for (relative, lookup) in pairs.archive_entries() {
        if !collectable_done_archive(relative) {
            continue;
        }
        let archive = bob_dir.join(relative);
        if !archive_mtime_in_window(&archive, earliest) {
            continue;
        }
        let source = match lookup {
            collect_done::ArchiveLookup::Bound(pair) => pair.source.clone(),
            collect_done::ArchiveLookup::Orphan { .. } => continue,
            collect_done::ArchiveLookup::Refused { reason, related } => {
                warnings.push(capture_active_tasks::bounded_warning(format!(
                    "could not attribute done archive {}: {reason} ({})",
                    relative.display(),
                    related
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                )));
                continue;
            }
        };
        if task_status_hooks::canonical_daily_date(&source).is_some() {
            continue;
        }
        let source_text = source.to_string_lossy().replace('\\', "/");
        let locator = routes
            .iter()
            .find(|(path, _)| path == &source_text)
            .map(|(_, route)| route.clone())
            .unwrap_or_else(|| {
                source
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("done")
                    .to_string()
            });
        #[cfg(test)]
        RELATED_BODY_OPENS.bump(bob_dir);
        match fs::read_to_string(&archive) {
            Ok(contents) => collect_from_note(
                &relative.to_string_lossy().replace('\\', "/"),
                &archive,
                &contents,
                &BTreeSet::new(),
                &locator,
                &locator,
                settings,
                agents_folder,
                today,
                earliest,
                false,
                exclude,
                seen,
                candidates,
                excluded,
                warnings,
            ),
            Err(error) => warnings.push(capture_active_tasks::bounded_warning(
                format!("failed to read {}: {error}", relative.display()),
            )),
        }
    }
}

fn collectable_done_archive(relative: &Path) -> bool {
    let name_ok = relative
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with("_done.md"));
    if !name_ok {
        return false;
    }
    relative.components().all(|component| {
        let std::path::Component::Normal(name) = component else {
            return true;
        };
        !name.to_str().is_some_and(|name| name.starts_with('.'))
            && !is_always_excluded_note_directory_name(name)
    })
}

fn archive_mtime_in_window(path: &Path, earliest: NaiveDate) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    file_mtime_date(modified).is_some_and(|date| date >= earliest)
}

fn file_mtime_date(modified: SystemTime) -> Option<NaiveDate> {
    Some(DateTime::<Local>::from(modified).naive_local().date())
}

fn candidate_key(
    note_path: &str,
    block_id: Option<&str>,
    digest: &str,
) -> String {
    match block_id {
        Some(id) => format!("{note_path}#{id}"),
        None => format!("{note_path}#{digest}"),
    }
}

fn candidate_kind(task: &note_tasks::NoteTask) -> CandidateKind {
    if task
        .block_id
        .as_deref()
        .is_some_and(|id| id.eq_ignore_ascii_case("prj"))
    {
        CandidateKind::Project
    } else if task.task_kind == Some("ref") {
        CandidateKind::Reading
    } else {
        CandidateKind::Task
    }
}

fn is_gtd_checklist(line: &str) -> bool {
    line.split_whitespace()
        .any(|token| token.eq_ignore_ascii_case("#gtd"))
}

fn created_date(line: &str) -> Option<NaiveDate> {
    if !line.contains("[created::") {
        return None;
    }
    let field = task_fields::inline_fields(line, "created")
        .into_iter()
        .next()?;
    task_fields::parse_strict_calendar_date(field.value.trim())
}

fn closed_info(
    line: &str,
    status_symbol: char,
    status_type: note_tasks::TaskStatusType,
    today: NaiveDate,
    earliest: NaiveDate,
) -> Option<ClosedInfo> {
    let date_text = ref_tasks::close_date(line)?;
    let date = task_fields::parse_strict_calendar_date(&date_text)?;
    if date < earliest || date > today {
        return None;
    }
    let status = if status_type == note_tasks::TaskStatusType::Cancelled
        || status_symbol == '-'
        || line.contains("[cancelled::")
        || line.contains("❌")
        || line.contains('✖')
    {
        ClosedStatus::Canceled
    } else {
        ClosedStatus::Done
    };
    let at = task_instants::task_instants(line)
        .closed_minute_text_on(Some(&date_text));
    Some(ClosedInfo {
        status,
        date,
        days_ago: (today - date).num_days(),
        at,
    })
}
