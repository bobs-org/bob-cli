//! Read-only eligibility for recording one task's past Pomodoro.
//!
//! This module deliberately stops at facts: it does not close a task, change
//! the ledger, or select a destination. Capture assembly can call it against
//! the same staged vault snapshot used by the close planner.
//!
//! The assembler in [`assemble`] is the production consumer; `bob capture
//! -T/--took` (phase `bob-cli-109.2`) is the CLI surface.

use std::{
    ops::Range,
    path::{Component, Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};

use super::{
    capture_pomodoro_close::{self, CloseVault},
    capture_pomodoro_start::{self, StartLink},
    capture_pomodoros::{self, PomodoroEntry, PomodoroState},
    note_tasks::{self, BlockIdLookup, NoteTaskSettings},
    pomodoro,
};
use crate::native::{
    config::PlanConfig,
    pomodoro_homes::{self, ClockResolution, TypeRules},
    pomodoro_themes::{self, Catalog},
    task_complete as engine, task_fields, task_status_hooks,
    vault_links::LinkResolution,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TookMode {
    /// A task that the current close is about to complete.
    OpenClose,
    /// A task already marked Done, with a completion date of today.
    AlreadyDoneToday,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookIdentity {
    /// Vault-relative task-note path.
    pub(crate) path: PathBuf,
    pub(crate) block_id: String,
}

pub(crate) struct TookDay<'a> {
    pub(crate) path: &'a Path,
    pub(crate) contents: &'a str,
}

pub(crate) struct TookEligibilityInput<'a> {
    pub(crate) identity: TookIdentity,
    pub(crate) task_contents: &'a str,
    pub(crate) day: Option<TookDay<'a>>,
    pub(crate) settings: &'a NoteTaskSettings,
    pub(crate) plan: &'a PlanConfig,
    pub(crate) catalog: &'a Catalog,
    pub(crate) today: NaiveDate,
    pub(crate) now: NaiveDateTime,
    pub(crate) mode: TookMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TookRefusal {
    NotTask,
    Canceled,
    EventTask,
    Recurring,
    Checklist,
    NotToday,
    RunningSession,
    NoPlaceholderLink,
    DuplicateLink,
}

impl TookRefusal {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotTask => "not_task",
            Self::Canceled => "canceled",
            Self::EventTask => "event_task",
            Self::Recurring => "recurring",
            Self::Checklist => "checklist",
            Self::NotToday => "not_today",
            Self::RunningSession => "running_session",
            Self::NoPlaceholderLink => "no_placeholder_link",
            Self::DuplicateLink => "duplicate_link",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookEligible {
    pub(crate) identity: TookIdentity,
    /// One-based source task line.
    pub(crate) source_line: usize,
    /// Name from the selected placeholder; absent for `- [ ] ()`.
    pub(crate) name: Option<String>,
    /// Count from the existing counted-session-link rule for that placeholder.
    pub(crate) sibling_link_count: usize,
    /// Zero-based, half-open range for the selected direct-child ledger bullet.
    pub(crate) bullet_range: Range<usize>,
    /// Effective type in the spelling from the current type catalog.
    pub(crate) effective_type: Option<String>,
    /// Normalized effective type key behind `effective_type`, for
    /// `agree::settle_closed`. Kept alongside the display spelling so the
    /// assemble phase (bob-cli-109.1.1.4) does not recompute it.
    pub(crate) effective_type_key: Option<String>,
    pub(crate) clock: ClockResolution,
    /// One-based source placeholder line, useful for fresh-coordinate checks.
    pub(crate) ledger_line: usize,
    /// Zero-based ordinal in the original day's Pomodoro scan. This pairs
    /// repeated identical placeholder headlines with their own removal.
    pub(crate) placeholder_ordinal: usize,
}

struct MatchedLink<'a> {
    entry: &'a PomodoroEntry,
    link: StartLink,
}

/// Recognize one task with exactly one live link under today's planned
/// Pomodoros. All paths are compared vault-relative after resolution so a
/// local link, staged note, unique basename, or aliased link names the same
/// `(path, block_id)` identity. Ambiguous targets never count as a match.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_eligibility<V: CloseVault + ?Sized>(
    vault: &V,
    task_path: &Path,
    input: TookEligibilityInput<'_>,
) -> Result<TookEligible, TookRefusal> {
    let identity_path = vault_relative(vault.bob_dir(), &input.identity.path);
    let source_path = vault_relative(vault.bob_dir(), task_path);
    if identity_path != source_path {
        return Err(TookRefusal::NotTask);
    }

    let task_scan = note_tasks::scan(input.task_contents, input.settings);
    let task = match task_scan.by_block_id(&input.identity.block_id) {
        BlockIdLookup::Found(task) => task,
        BlockIdLookup::NotATask { .. }
        | BlockIdLookup::Duplicate(_)
        | BlockIdLookup::Missing => return Err(TookRefusal::NotTask),
    };
    let source_line = task.line_index + 1;
    let line = input
        .task_contents
        .lines()
        .nth(task.line_index)
        .ok_or(TookRefusal::NotTask)?;
    if !super::super::projects::contains_task_tag(line) {
        return Err(TookRefusal::NotTask);
    }

    if task.status_type == note_tasks::TaskStatusType::Cancelled
        || task.status_symbol == '-'
    {
        return Err(TookRefusal::Canceled);
    }
    let source_relative = source_path.as_path();
    if super::super::event_task::event_task_at(
        source_relative,
        input.task_contents,
        task.line_index,
    )
    .is_some()
    {
        return Err(TookRefusal::EventTask);
    }
    if engine::is_recurring_task_line(line) {
        return Err(TookRefusal::Recurring);
    }
    if super::super::projects::contains_tag(line, "#gtd")
        && (super::super::projects::contains_tag(line, "#pre")
            || super::super::projects::contains_tag(line, "#post"))
    {
        return Err(TookRefusal::Checklist);
    }

    let Some(day) = input.day else {
        return Err(TookRefusal::NotToday);
    };
    let day_relative = vault_relative(vault.bob_dir(), day.path);
    if task_status_hooks::canonical_daily_date(&day_relative)
        != Some(input.today)
    {
        return Err(TookRefusal::NotToday);
    }
    match input.mode {
        TookMode::OpenClose => {
            if !task.status_type.is_open()
                || !engine::is_completable_status(task.status_symbol)
            {
                return Err(TookRefusal::NotToday);
            }
        }
        TookMode::AlreadyDoneToday => {
            if task.status_type != note_tasks::TaskStatusType::Done
                || !completion_is_today(line, input.today)
            {
                return Err(TookRefusal::NotToday);
            }
        }
    }

    // `now` is pinned at the caller boundary alongside today. The rule is
    // intentionally independent of elapsed time: every open timed row blocks.
    let _pinned_now = input.now;
    let ledger = capture_pomodoros::scan(day.contents);
    if ledger.entries.iter().any(|entry| {
        entry.state == PomodoroState::Open && entry.time_range.is_some()
    }) {
        return Err(TookRefusal::RunningSession);
    }

    let prepared = capture_pomodoro_start::prepare_session_scan(day.contents);
    let day_absolute = if day.path.is_absolute() {
        day.path.to_path_buf()
    } else {
        vault.bob_dir().join(day.path)
    };
    let mut matches = Vec::new();
    for entry in ledger.entries.iter().filter(|entry| {
        entry.state == PomodoroState::Open
            && entry.placeholder
            && entry.time_range.is_none()
    }) {
        let links = capture_pomodoro_start::list_queued_links_from_scan(
            &prepared,
            entry.line.saturating_sub(1),
        );
        for link in links {
            if link.block_id != input.identity.block_id {
                continue;
            }
            if let LinkResolution::Found(path) =
                vault.resolve_target(&day_absolute, &link.path_part)
                && vault_relative(vault.bob_dir(), &path) == identity_path
            {
                matches.push(MatchedLink { entry, link });
            }
        }
    }
    let matched = match matches.as_slice() {
        [] => return Err(TookRefusal::NoPlaceholderLink),
        [matched] => matched,
        [_, _, ..] => return Err(TookRefusal::DuplicateLink),
    };
    let placeholder_ordinal = ledger
        .entries
        .iter()
        .position(|entry| entry.line == matched.entry.line)
        .ok_or(TookRefusal::NoPlaceholderLink)?;

    let lines = task_status_hooks::logical_lines(day.contents);
    let line_refs = lines.to_vec();
    let section = pomodoro::pomodoros_section_range(&line_refs)
        .ok_or(TookRefusal::NoPlaceholderLink)?;
    let model = task_status_hooks::scan_pomodoros(&line_refs, section);
    let entry_index = model
        .entries
        .iter()
        .position(|entry| entry.line_index + 1 == matched.entry.line)
        .ok_or(TookRefusal::NoPlaceholderLink)?;
    let bullet = model
        .bullets
        .iter()
        .find(|bullet| {
            bullet.entry_index == entry_index
                && bullet.line_index + 1 == matched.link.ledger_line
                && bullet.dedicated
        })
        .ok_or(TookRefusal::NoPlaceholderLink)?;

    let mut resolver = capture_pomodoro_close::clock_resolver(vault);
    resolver.set_type_rules(TypeRules {
        reading: input.plan.reading_theme().map(str::to_string),
        default: input.plan.default_type().map(str::to_string),
    });
    let effective_type_key = pomodoro_themes::suggest::effective_type_key(
        &mut resolver,
        input.plan.reading_theme(),
        input.plan.default_type(),
        source_relative,
        line,
    );
    let effective_type = effective_type_key
        .as_ref()
        .map(|key| input.catalog.display_name(key, key));
    let clock =
        pomodoro_homes::effective_clock(&mut resolver, source_relative, line);

    Ok(TookEligible {
        identity: TookIdentity {
            path: identity_path,
            block_id: input.identity.block_id,
        },
        source_line,
        name: matched.entry.name.clone(),
        sibling_link_count: pomodoro_homes::counted_session_links(
            day.contents,
            matched.entry.line.saturating_sub(1),
        )
        .len()
        .saturating_sub(1),
        bullet_range: bullet.line_index..bullet.end_line,
        effective_type,
        effective_type_key,
        clock,
        ledger_line: matched.entry.line,
        placeholder_ordinal,
    })
}

fn completion_is_today(line: &str, today: NaiveDate) -> bool {
    let fields = task_fields::inline_fields(line, "completion");
    matches!(fields.as_slice(), [field]
        if task_fields::parse_strict_calendar_date(&field.value) == Some(today))
}

fn vault_relative(root: &Path, path: &Path) -> PathBuf {
    let path = if path.is_absolute() {
        path.strip_prefix(root).unwrap_or(path)
    } else {
        path
    };
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component.as_os_str());
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

pub(crate) mod assemble;
pub(crate) use assemble::{
    settle_took, TookAnswer, TookDisposition, TookSettleError, TookSettleInput,
    TookSettlement,
};
pub(crate) mod offer;

#[cfg(test)]
mod tests;
