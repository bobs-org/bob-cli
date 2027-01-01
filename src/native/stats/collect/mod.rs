//! Collected daily tallies: run the configured source commands and write
//! what they confirm into each finished day's note.
//!
//! An unknown value is never written, not even as zero. A tally and its
//! details are written together or not at all. Sources run before
//! the maintenance lock is taken; the write then rereads every note under it.
//! `bob stats collect` and `bob nightly` share all of this.

pub(crate) mod cli;
mod days;
mod nightly;
mod note;
mod output;
mod source;

use std::{collections::BTreeMap, path::Path};

use chrono::NaiveDate;

pub(crate) use nightly::{nightly_step, prepare_nightly, PreparedNumbers};

use self::{
    days::{DayPlan, Window},
    note::{read_values, set_values, NoteRead},
};
use crate::native::{
    config::{
        stats_numbers::{NumberDef, NumberKind},
        StatsConfig,
    },
    host_catalog::{
        run_locked, staged_rewrites, CommitInfo, FileEdit, PlannedTxn,
        ReadDependencies,
    },
    ob::ChildEnv,
    vault_rewrite::TxnFailure,
};

/// Days collected and committed together by a standalone run, so an
/// interrupted backfill keeps the groups it finished.
const GROUP_DAYS: usize = 14;
/// Attempts at one write. A backfill outlives many short maintenance runs,
/// so a busy lock or a note edited in between is tried again.
const LOCK_ATTEMPTS: usize = 10;

/// One finished source command.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceRun {
    source: String,
    date: NaiveDate,
    /// Why nothing from this run is trusted.
    error: Option<String>,
}

/// What the sources said: a value or a reason for each property of each day.
#[derive(Debug, Default)]
struct Collected {
    runs: Vec<SourceRun>,
    values: BTreeMap<(NaiveDate, String), Result<i64, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// A blank now has a value.
    Filled,
    /// A recount changed the value.
    Replaced,
    /// The recount agrees with the note.
    Unchanged,
    /// The value already in the note stays.
    Kept,
    /// Still unknown.
    Blank,
    /// The day has no note, so there is nothing to fill.
    NoNote,
    /// The note arrived after the sources ran.
    TooLate,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Replaced => "replaced",
            Self::Unchanged => "unchanged",
            Self::Kept => "kept",
            Self::Blank => "blank",
            Self::NoNote => "no_note",
            Self::TooLate => "too_late",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NumberOutcome {
    id: String,
    label: String,
    kind: NumberKind,
    source: String,
    before: Option<i64>,
    after: Option<i64>,
    status: Status,
    reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DayOutcome {
    date: NaiveDate,
    path: String,
    numbers: Vec<NumberOutcome>,
}

impl NumberOutcome {
    fn new(
        number: &NumberDef,
        source: &str,
        (before, after): (Option<i64>, Option<i64>),
        status: Status,
        reason: Option<String>,
    ) -> Self {
        Self {
            id: number.id.clone(),
            label: number.property_label(),
            kind: number.kind,
            source: source.to_string(),
            before,
            after,
            status,
            reason,
        }
    }
}

impl DayOutcome {
    fn has(&self, status: Status) -> bool {
        self.numbers.iter().any(|number| number.status == status)
    }
}

/// Run each needed source once per planned day.
fn collect(
    config: &StatsConfig,
    plans: &[DayPlan],
    mut progress: impl FnMut(&str, NaiveDate),
) -> Collected {
    let numbers = &config.numbers;
    let mut collected = Collected::default();
    for plan in plans.iter().filter(|plan| plan.problem.is_none()) {
        for source in &numbers.sources {
            let wanted: Vec<_> = numbers
                .collected()
                .filter(|(number, origin)| {
                    origin.source == source.name
                        && plan.wanted.contains(&number.id)
                })
                .collect();
            if wanted.is_empty() {
                continue;
            }
            progress(&source.name, plan.date);
            let output = source::run(source, plan.date);
            for (number, origin) in wanted {
                let value =
                    output.as_ref().map_err(Clone::clone).and_then(|output| {
                        value_at(output, number, &origin.pointer)
                    });
                collected
                    .values
                    .insert((plan.date, number.id.clone()), value);
            }
            collected.runs.push(SourceRun {
                source: source.name.clone(),
                date: plan.date,
                error: output.err(),
            });
        }
    }
    collected
}

/// The value a source gives for one property, if reports can use it.
fn value_at(
    output: &serde_json::Value,
    number: &NumberDef,
    pointer: &str,
) -> Result<i64, String> {
    let value = source::number_at(output, pointer)?;
    if number.kind == NumberKind::Percent && value.checked_mul(100).is_none() {
        return Err(format!("{pointer} is {value}, too large for a percent"));
    }
    Ok(value)
}

/// What the sources gave for `tally` and its details on one day, in order.
/// They come from one run, so if any is unusable none of them is used.
fn group_values(
    tally: &NumberDef,
    plan: &DayPlan,
    collected: &Collected,
) -> Vec<Result<i64, String>> {
    let values: Vec<Result<i64, String>> = tally
        .members()
        .map(|number| {
            collected
                .values
                .get(&(plan.date, number.id.clone()))
                .cloned()
                .unwrap_or_else(|| {
                    Err(plan
                        .problem
                        .clone()
                        .unwrap_or_else(|| "it was not collected".to_string()))
                })
        })
        .collect();
    let Some(reason) = values.iter().find_map(|value| value.clone().err())
    else {
        return values;
    };
    values
        .into_iter()
        .map(|value| value.and(Err(reason.clone())))
        .collect()
}

/// Decide one day against its current note. Returns the new contents when
/// they differ.
fn settle_day(
    vault: &Path,
    config: &StatsConfig,
    plan: &DayPlan,
    collected: &Collected,
) -> (DayOutcome, Option<FileEdit>) {
    let read = read_values(&vault.join(&plan.path), &plan.wanted);
    let mut changes = Vec::new();
    let mut numbers = Vec::new();
    for tally in &config.numbers.numbers {
        let Some(origin) = &tally.origin else {
            continue;
        };
        if !plan.wanted.contains(&tally.id) {
            continue;
        }
        let before = |number: &NumberDef| match &read {
            NoteRead::Values { values, .. } => values[&number.id],
            _ => None,
        };
        // One blank rewrites the whole group, so a new value never sits
        // beside one from an earlier count.
        let recount = plan.recount
            || tally.members().any(|number| before(number).is_none());
        for (number, value) in
            tally.members().zip(group_values(tally, plan, collected))
        {
            let before = before(number);
            let (after, status, reason) = match (&read, before, value) {
                (NoteRead::Missing, ..) => (None, Status::NoNote, None),
                (NoteRead::Unusable(reason), ..) => {
                    (None, Status::Blank, Some(reason.clone()))
                }
                (_, Some(before), Err(reason)) => {
                    (Some(before), Status::Kept, Some(reason))
                }
                (_, None, Err(reason)) => (None, Status::Blank, Some(reason)),
                (_, Some(before), Ok(value)) if before == value => {
                    (Some(value), Status::Unchanged, None)
                }
                (_, Some(before), Ok(_)) if !recount => {
                    (Some(before), Status::Kept, None)
                }
                (_, before, Ok(value)) => {
                    changes.push((number.id.clone(), value));
                    let status = match before {
                        Some(_) => Status::Replaced,
                        None => Status::Filled,
                    };
                    (Some(value), status, None)
                }
            };
            numbers.push(NumberOutcome::new(
                number,
                &origin.source,
                (before, after),
                status,
                reason,
            ));
        }
    }
    let edit = match &read {
        NoteRead::Values { contents, .. } if !changes.is_empty() => {
            let order: Vec<String> = config
                .numbers
                .properties()
                .map(|number| number.id.clone())
                .collect();
            match set_values(contents, &order, &changes) {
                Ok(after) => Some(FileEdit {
                    path: plan.path.clone(),
                    before: contents.clone(),
                    after,
                }),
                Err(reason) => {
                    undo_changes(&mut numbers, &reason);
                    None
                }
            }
        }
        _ => None,
    };
    let outcome = DayOutcome {
        date: plan.date,
        path: plan.path.to_string_lossy().replace('\\', "/"),
        numbers,
    };
    (outcome, edit)
}

/// The note refused the edit, so its values stay as they were.
fn undo_changes(numbers: &mut [NumberOutcome], reason: &str) {
    for number in numbers {
        if matches!(number.status, Status::Filled | Status::Replaced) {
            number.after = number.before;
            number.status = match number.before {
                Some(_) => Status::Kept,
                None => Status::Blank,
            };
            number.reason = Some(reason.to_string());
        }
    }
}

/// Plan one write from the notes as they are now. The caller holds the lock.
fn plan_write(
    vault: &Path,
    config: &StatsConfig,
    plans: &[DayPlan],
    collected: &Collected,
) -> PlannedTxn<Vec<DayOutcome>> {
    let (outcomes, edits): (Vec<_>, Vec<_>) = plans
        .iter()
        .map(|plan| settle_day(vault, config, plan, collected))
        .unzip();
    let edits: Vec<FileEdit> = edits.into_iter().flatten().collect();
    let files = staged_rewrites(vault, &edits);
    let written: Vec<_> = files
        .iter()
        .map(|file| (file.target.clone(), file.updated_target.clone()))
        .collect();
    let notes = if files.len() == 1 { "note" } else { "notes" };
    PlannedTxn {
        subject: format!(
            "stats: collect daily tallies ({} {notes})",
            files.len()
        ),
        files,
        appends: Vec::new(),
        removals: Vec::new(),
        deps: ReadDependencies::default(),
        verify: Box::new(move || {
            for (path, expected) in written {
                let actual = std::fs::read_to_string(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if actual != expected {
                    return Err(format!("{} changed", path.display()));
                }
            }
            Ok(())
        }),
        context: outcomes,
        kind: "daily tally",
    }
}

/// Retry a write that lost a race. Every attempt plans from fresh notes.
fn with_retries<T>(
    mut attempt: impl FnMut() -> Result<T, TxnFailure>,
) -> Result<T, TxnFailure> {
    let mut tries = 1;
    loop {
        match attempt() {
            Err(failure)
                if tries < LOCK_ATTEMPTS
                    && matches!(failure.code, "lock_busy" | "stale_note") =>
            {
                tries += 1;
            }
            result => return result,
        }
    }
}

/// What a standalone run did.
#[derive(Debug, Default)]
struct Report {
    dry_run: bool,
    days: Vec<DayOutcome>,
    runs: Vec<SourceRun>,
    commits: Vec<CommitInfo>,
    warnings: Vec<String>,
    failure: Option<TxnFailure>,
}

impl Report {
    fn blank(&self) -> usize {
        self.days
            .iter()
            .flat_map(|day| &day.numbers)
            .filter(|number| number.status == Status::Blank)
            .count()
    }

    fn exit_code(&self) -> i32 {
        i32::from(self.failure.is_some() || self.blank() > 0)
    }
}

/// Work through the window in groups, each with one lock and one commit.
fn run_standalone(
    vault: &Path,
    config: &StatsConfig,
    window: Window,
    today: NaiveDate,
    dry_run: bool,
    json: bool,
    child_env: &ChildEnv,
    mut on_group: impl FnMut(&[DayOutcome]),
) -> Report {
    let mut report = Report {
        dry_run,
        ..Report::default()
    };
    let plans = days::choose(vault, config, window, today);
    for group in plans.chunks(GROUP_DAYS) {
        let collected = collect(config, group, |source, date| {
            crate::native::style::stderr_progress_line(&format!(
                "collecting {date} from {source}…"
            ));
        });
        let settled =
            if dry_run || !collected.values.values().any(Result::is_ok) {
                // Nothing to write, so nothing to lock or sync.
                Ok(group
                    .iter()
                    .map(|plan| settle_day(vault, config, plan, &collected).0)
                    .collect::<Vec<_>>())
            } else {
                with_retries(|| {
                    run_locked(vault, child_env, json, "daily tally", || {
                        Ok(plan_write(vault, config, group, &collected))
                    })
                })
                .map(|result| {
                    report.commits.extend(result.commit);
                    report.warnings.extend(result.post_sync_warning);
                    result.context
                })
            };
        report.runs.extend(collected.runs);
        match settled {
            Ok(days) => {
                on_group(&days);
                report.days.extend(days);
            }
            Err(failure) => {
                report.failure = Some(failure);
                break;
            }
        }
    }
    report
}

/// Why this host may not write collected tallies.
fn wrong_host(config: &StatsConfig, host: &str) -> Option<String> {
    let configured = config.numbers.host.as_deref()?;
    (configured != host).then(|| {
        format!("daily tallies are collected on {configured}, not on {host}")
    })
}
