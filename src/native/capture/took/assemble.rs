//! Identity-scoped Took record planner (assemble phase, `bob-cli-109.1.1.4`).
//!
//! This composes the three landed pieces — eligibility (`check_eligibility`),
//! window planning (`pomodoro_past::plan_member`), and the scoped retirement
//! override (`retire_completed_links_with_override`) — into one
//! side-effect-free settle over staged text. There is no CLI surface here:
//! `bob-cli-109.2` wires `-T` on top of [`settle_took`].
//!
//! Contract (from `plan:202612/took_record_engine.md` § Assemble):
//!
//! - Accept zero or one parsed past answer. Eligibility and window planning
//!   stay independently callable for previews; this entry point only
//!   composes them.
//! - For an open task the caller passes the pre-close task text (the facts
//!   the preview retained) with the current post-successor day. At
//!   application the unique source is reconfirmed by identity and fresh
//!   coordinates are derived on the trimmed snapshot before anything moves.
//!   The already-Done path handles only this identity and the ledger.
//! - A recording gates a supplied name through the configured-type check,
//!   derives the row name with `agree::settle_closed` over just the
//!   selected task's worked type, applies trims to the same snapshot,
//!   retires with `FreshRow`, then files the new block chronologically with
//!   `set_ledger_clock`. Zero skips time planning and retires `Consume`.
//! - Capture's touched-entry agreement is preserved for surviving open
//!   entries. Every failure leaves the input unchanged: all work happens on
//!   local postimages. Task close dates and minutes stay with their owner;
//!   this planner never touches the task note.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};

use super::super::{
    capture_pomodoros::{canonicalize_exact_name, canonicalize_pomodoro_name},
    pomodoro_close::SnapshotCloseVault,
    pomodoro_past::{apply_trim_plans, file_completed_block, plan_member},
    pomodoro_start::refuse_unmintable_pomodoro_name,
    set_ledger_clock, CaptureError, ClockKind,
};
use super::{
    check_eligibility, TookDay, TookEligibilityInput, TookEligible,
    TookIdentity, TookMode, TookRefusal,
};
use crate::native::{
    capture_language::PomodoroPastSpec,
    config::PlanConfig,
    note_tasks::NoteTaskSettings,
    pomodoro_themes::{
        agree::{settle_closed, WorkedType},
        agree_apply::{
            agree_ledger_entries, touched_open_entry_lines, EntrySelector,
            SnapshotTaskTypeLookup,
        },
        Catalog,
    },
    task_complete::retirement::{
        retire_completed_links_with_override, LedgerRetirement, LinkStatus,
    },
    task_status_hooks::{
        kept_notes_display_text, RawReference, TookRetirementDestination,
        TookRetirementOverride,
    },
};

/// A parsed Took answer: `0` consumes the link, otherwise the duration part
/// of the `x=` grammar with an optional configured-type name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TookAnswer {
    Zero,
    Past(PomodoroPastSpec),
}

/// Inputs for one identity-scoped settle.
pub(crate) struct TookSettleInput<'a> {
    pub(crate) bob_dir: &'a Path,
    /// The task identity being recorded (vault-relative path, block ID).
    pub(crate) identity: TookIdentity,
    /// Absolute path of the staged task note.
    pub(crate) task_path: &'a Path,
    /// Staged task-note text: pre-close text for `OpenClose`, the current
    /// Done text (completion dated today) for `AlreadyDoneToday`.
    pub(crate) task_contents: &'a str,
    /// Absolute path of the current (post-successor) day file.
    pub(crate) day_path: &'a Path,
    /// Current day text.
    pub(crate) day_contents: &'a str,
    pub(crate) settings: &'a NoteTaskSettings,
    pub(crate) plan: &'a PlanConfig,
    pub(crate) catalog: &'a Catalog,
    pub(crate) today: NaiveDate,
    pub(crate) now: NaiveDateTime,
    pub(crate) mode: TookMode,
    /// All batch-completed identities (vault-relative path, block ID). The
    /// already-Done path carries only this identity.
    pub(crate) completed: &'a BTreeSet<(PathBuf, String)>,
    /// Link liveness for the current day (see `compute_link_statuses`).
    pub(crate) link_statuses: &'a BTreeMap<RawReference, LinkStatus>,
    pub(crate) answer: TookAnswer,
    /// Windows already recorded in this batch for same-batch guards.
    pub(crate) recorded_windows: &'a [(i64, i64)],
}

/// How the selected link left the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TookDisposition {
    Moved,
    Consumed,
}

/// The filed past row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookFiledRow {
    /// One-based filed headline line.
    pub(crate) line: usize,
    pub(crate) name: String,
    /// `"on"` or `"off"`.
    pub(crate) clock: String,
    pub(crate) minutes: u64,
    /// Canonical `"HHMM-HHMM"` range.
    pub(crate) window: String,
}

/// One applied headline trim, for receipts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookTrimInfo {
    /// One-based headline line.
    pub(crate) line: usize,
    pub(crate) name: String,
    pub(crate) taken: u64,
    pub(crate) remaining: u64,
    pub(crate) clock: String,
}

/// The settled day plus its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TookSettlement {
    pub(crate) day_text: String,
    pub(crate) retirement: LedgerRetirement,
    pub(crate) disposition: TookDisposition,
    /// One-based fresh source bullet line.
    pub(crate) source_line: usize,
    pub(crate) source_name: Option<String>,
    pub(crate) filed_row: Option<TookFiledRow>,
    pub(crate) trims: Vec<TookTrimInfo>,
}

/// Typed settle refusal. Every variant leaves the input unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TookSettleError {
    /// Eligibility refused; carries the stable `TookRefusal`.
    Ineligible(TookRefusal),
    /// A supplied name is not a configured type.
    NameRejected { message: String },
    /// Window planning refused (overlap, bounds, midnight, repair).
    WindowRefused {
        message: String,
        code: Option<String>,
    },
    /// Scoped retirement failed closed (changed, struck, or non-dedicated
    /// source, or an identity outside the retirement set).
    SourceRefused { reason: String },
}

impl TookSettleError {
    /// Stable machine string for tests and receipts.
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Ineligible(reason) => reason.as_str(),
            Self::NameRejected { .. } => "name_not_configured",
            Self::WindowRefused {
                code: Some(code), ..
            } => code.as_str(),
            Self::WindowRefused { code: None, .. } => "window_refused",
            Self::SourceRefused { reason } => reason.as_str(),
        }
    }
}

impl From<TookRefusal> for TookSettleError {
    fn from(reason: TookRefusal) -> Self {
        Self::Ineligible(reason)
    }
}

fn window_refused(error: &CaptureError) -> TookSettleError {
    TookSettleError::WindowRefused {
        message: error.message.clone(),
        code: error.code().map(str::to_string),
    }
}

/// Settle one Took answer for one task identity.
///
/// See the module docs for the input contract. Returns the proposed day
/// text with the ordinary retirement result, the moved/consumed
/// disposition, source metadata, the optional filed row, and trim
/// information. Any `Err` leaves the caller's day and task text unchanged.
pub(crate) fn settle_took(
    input: &TookSettleInput<'_>,
) -> Result<TookSettlement, TookSettleError> {
    let staged = staged_snapshot(input);
    let vault =
        SnapshotCloseVault::from_staged(input.bob_dir.to_path_buf(), staged);
    let eligible = check_eligibility(
        &vault,
        input.task_path,
        TookEligibilityInput {
            identity: input.identity.clone(),
            task_contents: input.task_contents,
            day: Some(TookDay {
                path: input.day_path,
                contents: input.day_contents,
            }),
            settings: input.settings,
            plan: input.plan,
            catalog: input.catalog,
            today: input.today,
            now: input.now,
            mode: input.mode,
        },
    )
    .map_err(TookSettleError::Ineligible)?;

    match &input.answer {
        TookAnswer::Zero => settle_zero(input, &eligible),
        TookAnswer::Past(spec) => settle_record(input, &eligible, spec),
    }
}

fn staged_snapshot(
    input: &TookSettleInput<'_>,
) -> BTreeMap<PathBuf, Option<String>> {
    let mut staged = BTreeMap::new();
    staged.insert(
        input.task_path.to_path_buf(),
        Some(input.task_contents.to_string()),
    );
    staged.insert(
        input.day_path.to_path_buf(),
        Some(input.day_contents.to_string()),
    );
    staged
}

fn eligibility_on(
    input: &TookSettleInput<'_>,
    vault: &SnapshotCloseVault,
    day_contents: &str,
) -> Result<TookEligible, TookSettleError> {
    check_eligibility(
        vault,
        input.task_path,
        TookEligibilityInput {
            identity: input.identity.clone(),
            task_contents: input.task_contents,
            day: Some(TookDay {
                path: input.day_path,
                contents: day_contents,
            }),
            settings: input.settings,
            plan: input.plan,
            catalog: input.catalog,
            today: input.today,
            now: input.now,
            mode: input.mode,
        },
    )
    .map_err(TookSettleError::Ineligible)
}

/// Gate a supplied answer name through the configured-type check, mirroring
/// the ordinary `x=` member target resolution.
fn gate_supplied_name(
    spec: &PomodoroPastSpec,
) -> Result<Option<String>, TookSettleError> {
    let Some(name) = spec.name.as_deref() else {
        return Ok(None);
    };
    let canonical = if spec.name_is_literal {
        canonicalize_exact_name(name)
    } else {
        canonicalize_pomodoro_name(name)
    }
    .ok_or_else(|| TookSettleError::NameRejected {
        message: format!("cannot record Took Pomodoro `#{name}`"),
    })?;
    refuse_unmintable_pomodoro_name(
        &canonical,
        name,
        spec.name_is_literal,
        "x=",
    )
    .map_err(|error| TookSettleError::NameRejected {
        message: error.message.clone(),
    })?;
    Ok(Some(canonical))
}

/// Derive the row name with `settle_closed` over just the selected task's
/// worked type: the supplied valid name or the placeholder starts, the
/// placeholder is the fallback, and a typed task under an unnamed source
/// still names its type.
fn settle_row_name(
    eligible: &TookEligible,
    supplied: Option<String>,
    catalog: &Catalog,
) -> String {
    let worked: Vec<WorkedType> =
        match (&eligible.effective_type_key, &eligible.effective_type) {
            (Some(key), Some(display)) => vec![WorkedType {
                key: key.clone(),
                name: display.clone(),
            }],
            _ => Vec::new(),
        };
    let starting = supplied
        .or_else(|| eligible.name.clone())
        .unwrap_or_default();
    let settled = settle_closed(&starting, &worked, &catalog.theme_sources());
    if settled.trim().is_empty() {
        return worked
            .first()
            .map(|item| item.name.clone())
            .unwrap_or_default();
    }
    settled
}

fn clock_kind(eligible: &TookEligible) -> (ClockKind, &'static str) {
    if eligible.clock.off_clock {
        (ClockKind::OffClock, "off")
    } else {
        (ClockKind::Worked, "on")
    }
}

fn settle_record(
    input: &TookSettleInput<'_>,
    eligible: &TookEligible,
    spec: &PomodoroPastSpec,
) -> Result<TookSettlement, TookSettleError> {
    // Window planning stays independently callable for previews; the compose
    // below only consumes its output.
    let placement = plan_member(
        spec,
        input.day_contents,
        input.today,
        input.now,
        input.recorded_windows,
    )
    .map_err(|error| window_refused(&error))?;
    let supplied = gate_supplied_name(spec)?;
    // Trims rewrite only headline spans, so line numbers stay stable; the
    // retirement below still runs against the same snapshot.
    let trimmed = apply_trim_plans(input.day_contents, &placement.trims);
    // Reconfirm the unique source by identity and derive fresh coordinates
    // on the trimmed snapshot before moving anything.
    let trimmed_staged = {
        let mut staged = staged_snapshot(input);
        staged.insert(input.day_path.to_path_buf(), Some(trimmed.clone()));
        staged
    };
    let trimmed_vault = SnapshotCloseVault::from_staged(
        input.bob_dir.to_path_buf(),
        trimmed_staged,
    );
    let fresh = eligibility_on(input, &trimmed_vault, &trimmed)?;
    if fresh.identity != eligible.identity {
        return Err(TookSettleError::SourceRefused {
            reason: "missing_or_changed_source".to_string(),
        });
    }
    let row_name = settle_row_name(&fresh, supplied, input.catalog);
    let (kind, clock) = clock_kind(&fresh);
    let override_spec = TookRetirementOverride {
        identity: (
            fresh.identity.path.clone(),
            fresh.identity.block_id.clone(),
        ),
        source_range: fresh.bullet_range.clone(),
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        &trimmed,
        input.completed,
        input.link_statuses,
        input.settings,
        Some(&override_spec),
    );
    let Some(took_block) = retirement.took_block.clone() else {
        return Err(TookSettleError::SourceRefused {
            reason: retirement
                .took_error
                .unwrap_or_else(|| "missing_fresh_block".to_string()),
        });
    };
    let window_text = set_ledger_clock(&placement.window.time_range_text, kind);
    let headline = if row_name.trim().is_empty() {
        format!("- [x] {window_text}")
    } else {
        format!("- [x] {window_text} — {row_name}")
    };
    let block = format!("{headline}\n{took_block}");
    let (filed, headline_index) = file_completed_block(
        &retirement.text,
        &block,
        placement.window.start_min,
    )
    .map_err(|error| window_refused(&error))?;
    let agreed = agree_surviving_entries(input, &filed);
    let trims = placement
        .trims
        .iter()
        .map(|trim| TookTrimInfo {
            line: trim.line,
            name: trim.name.clone(),
            taken: trim.taken,
            remaining: trim.remaining,
            clock: trim.clock.clone(),
        })
        .collect();
    Ok(TookSettlement {
        day_text: agreed,
        retirement,
        disposition: TookDisposition::Moved,
        source_line: fresh.bullet_range.start + 1,
        source_name: fresh.name.clone(),
        filed_row: Some(TookFiledRow {
            line: headline_index + 1,
            name: row_name,
            clock: clock.to_string(),
            minutes: placement.window.minutes,
            window: placement.window.range_text.clone(),
        }),
        trims,
    })
}

fn settle_zero(
    input: &TookSettleInput<'_>,
    eligible: &TookEligible,
) -> Result<TookSettlement, TookSettleError> {
    // Zero skips time planning entirely and consumes the link.
    let task_line = input
        .task_contents
        .lines()
        .nth(eligible.source_line.saturating_sub(1))
        .unwrap_or("");
    let clean_text = kept_notes_display_text(
        task_line,
        &input.settings.global_filter,
        Some(&eligible.identity.block_id),
    );
    let override_spec = TookRetirementOverride {
        identity: (
            eligible.identity.path.clone(),
            eligible.identity.block_id.clone(),
        ),
        source_range: eligible.bullet_range.clone(),
        destination: TookRetirementDestination::Consume { clean_text },
    };
    let retirement = retire_completed_links_with_override(
        input.day_contents,
        input.completed,
        input.link_statuses,
        input.settings,
        Some(&override_spec),
    );
    if let Some(reason) = retirement.took_error.clone() {
        return Err(TookSettleError::SourceRefused { reason });
    }
    let agreed = agree_surviving_entries(input, &retirement.text);
    Ok(TookSettlement {
        day_text: agreed,
        retirement,
        disposition: TookDisposition::Consumed,
        source_line: eligible.bullet_range.start + 1,
        source_name: eligible.name.clone(),
        filed_row: None,
        trims: Vec::new(),
    })
}

/// Preserve capture's touched-entry agreement for surviving open entries.
/// Only entries whose children changed against the input day are renamed;
///
/// the new closed row and untouched placeholders are never candidates.
fn agree_surviving_entries(input: &TookSettleInput<'_>, filed: &str) -> String {
    let touched = touched_open_entry_lines(input.day_contents, filed);
    if touched.is_empty() {
        return filed.to_string();
    }
    let day_relative = input
        .day_path
        .strip_prefix(input.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| input.day_path.to_path_buf());
    let task_relative = input
        .task_path
        .strip_prefix(input.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| input.task_path.to_path_buf());
    let mut staged = BTreeMap::new();
    staged.insert(task_relative.clone(), input.task_contents.to_string());
    staged.insert(
        input.bob_dir.join(&task_relative),
        input.task_contents.to_string(),
    );
    staged.insert(day_relative.clone(), filed.to_string());
    let sources = input.catalog.theme_sources();
    let mut lookup = SnapshotTaskTypeLookup::new(
        input.bob_dir,
        &day_relative,
        filed,
        staged,
    );
    // Absolute keys as well: staged lookups accept either spelling.
    let outcome = agree_ledger_entries(
        filed,
        &day_relative,
        &EntrySelector::Lines(touched),
        &mut lookup,
        &sources,
    );
    outcome.contents
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::native::{
        capture_language::{
            parse_capture_text_with_options, CaptureKind, CaptureParseOptions,
        },
        capture_pomodoro_close::CloseVault,
        capture_pomodoros::{self, PomodoroState},
        day_span::{
            adapter::adapt_scan,
            compute::{compute, DaySpanPolicy},
        },
        task_complete::retirement::retire_completed_links,
        task_status_hooks::{self},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct TempVault {
        path: PathBuf,
    }

    impl TempVault {
        fn new() -> Self {
            let suffix = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "bob-took-assemble-{}-{suffix}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temporary vault");
            Self { path }
        }

        fn write(&self, relative: &str, contents: &str) -> PathBuf {
            let absolute = self.path.join(relative);
            if let Some(parent) = absolute.parent() {
                fs::create_dir_all(parent).expect("create note directory");
            }
            fs::write(&absolute, contents).expect("write note fixture");
            absolute
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn settings() -> NoteTaskSettings {
        task_status_hooks::parse_tasks_settings(
            Path::new(".obsidian/tasks.json"),
            None,
        )
    }

    fn catalog(pairs: &[(&str, &str)]) -> Catalog {
        let configured: Vec<(String, String)> = pairs
            .iter()
            .map(|(key, name)| ((*key).to_string(), (*name).to_string()))
            .collect();
        Catalog::for_suggest(&[], &configured, &[], BTreeMap::new(), &[], &[])
    }

    fn done(path: &str) -> LinkStatus {
        LinkStatus::Done {
            path: PathBuf::from(path),
        }
    }

    fn live(path: &str, status: char) -> LinkStatus {
        LinkStatus::Live {
            path: PathBuf::from(path),
            status,
        }
    }

    fn reference(target: &str, block_id: &str) -> RawReference {
        RawReference {
            target: target.to_string(),
            block_id: block_id.to_string(),
        }
    }

    fn completed(pairs: &[(&str, &str)]) -> BTreeSet<(PathBuf, String)> {
        pairs
            .iter()
            .map(|(path, block_id)| {
                (PathBuf::from(path), (*block_id).to_string())
            })
            .collect()
    }

    fn statuses(
        pairs: &[(&str, &str, LinkStatus)],
    ) -> BTreeMap<RawReference, LinkStatus> {
        pairs
            .iter()
            .map(|(target, block_id, status)| {
                (reference(target, block_id), status.clone())
            })
            .collect()
    }

    fn answer(raw: &str) -> TookAnswer {
        let parsed = parse_capture_text_with_options(
            raw,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .unwrap_or_else(|error| panic!("{raw}: {error}"));
        match parsed.kind {
            CaptureKind::PomodoroPast { spec } => TookAnswer::Past(spec),
            other => panic!("{raw}: expected past spec, got {other:?}"),
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 16).expect("valid date")
    }

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        today()
            .and_hms_opt(hour, minute, 0)
            .expect("valid datetime")
    }

    const DEV_TASK: &str = "- [ ] Read Claude reset support request #task ^ref-claude-reset-support-request\n";
    const JOB_TASK: &str = "- [ ] Paperclip founding engineer role #task ^ref-paperclip-founding-engineer\n";

    fn bug_day() -> &'static str {
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_fixture(
        vault: &TempVault,
        task_rel: &str,
        block_id: &str,
        task_contents: &str,
        day_rel: &str,
        day_contents: &str,
        mode: TookMode,
        completed: &BTreeSet<(PathBuf, String)>,
        link_statuses: &BTreeMap<RawReference, LinkStatus>,
        answer: TookAnswer,
        settings: &NoteTaskSettings,
        plan: &PlanConfig,
        catalog: &Catalog,
        now: NaiveDateTime,
    ) -> Result<TookSettlement, TookSettleError> {
        let task_path = vault.write(task_rel, task_contents);
        let day_path = vault.write(day_rel, day_contents);
        settle_took(&TookSettleInput {
            bob_dir: &vault.path,
            identity: TookIdentity {
                path: PathBuf::from(task_rel),
                block_id: block_id.to_string(),
            },
            task_path: &task_path,
            task_contents,
            day_path: &day_path,
            day_contents,
            settings,
            plan,
            catalog,
            today: today(),
            now,
            mode,
            completed,
            link_statuses,
            answer,
            recorded_windows: &[],
        })
    }

    /// Shared settle inputs for the bug-family fixtures.
    type BugInputs = (
        NoteTaskSettings,
        PlanConfig,
        Catalog,
        BTreeSet<(PathBuf, String)>,
        BTreeMap<RawReference, LinkStatus>,
    );

    fn bug_inputs(vault: &TempVault) -> BugInputs {
        vault.write("job.md", JOB_TASK);
        (
            settings(),
            PlanConfig::default(),
            catalog(&[]),
            completed(&[("dev.md", "ref-claude-reset-support-request")]),
            statuses(&[
                ("dev", "ref-claude-reset-support-request", done("dev.md")),
                (
                    "job",
                    "ref-paperclip-founding-engineer",
                    live("job.md", ' '),
                ),
            ]),
        )
    }

    /// Parent §1 regression: `1` at 14:53 files the exact bytes.
    #[test]
    fn bug_fixture_records_exact_bytes() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("bug fixture settles");
        assert_eq!(settlement.disposition, TookDisposition::Moved);
        assert_eq!(settlement.source_name.as_deref(), Some("READ"));
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.line, 5);
        assert_eq!(filed.name, "READ");
        assert_eq!(filed.clock, "on");
        assert_eq!(filed.minutes, 5);
        assert_eq!(filed.window, "1450-1455");
        assert!(settlement.trims.is_empty());
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "- [ ] () — READ\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// Reparse the bug result through the real ledger readers, the day-span
    /// engine, and task attribution: 15 Worked minutes, 55 Gap minutes, 10
    /// FIX and 5 READ with the five credited to dev alone.
    #[test]
    fn bug_fixture_metrics_reparse() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("bug fixture settles");
        let settled = settlement.day_text.clone();

        // Real ledger reader: two closed rows, one surviving placeholder.
        let scan = capture_pomodoros::scan(&settled);
        assert!(scan.has_section);
        let closed: Vec<_> = scan
            .entries
            .iter()
            .filter(|entry| entry.state == PomodoroState::Completed)
            .collect();
        assert_eq!(closed.len(), 2);
        assert_eq!(
            closed
                .iter()
                .map(|entry| entry.name.clone().unwrap_or_default())
                .collect::<Vec<_>>(),
            vec!["FIX".to_string(), "READ".to_string()]
        );
        let open: Vec<_> = scan
            .entries
            .iter()
            .filter(|entry| entry.state == PomodoroState::Open)
            .collect();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].name.as_deref(), Some("READ"));

        // Day-span engine over the same bytes.
        let rows = adapt_scan(&settled, &scan);
        let span =
            compute(&rows, &DaySpanPolicy::today(today(), 14 * 60 + 53, None));
        assert_eq!(span.tracked.worked, 15);
        assert_eq!(span.gaps_minutes, 55);

        // Per-type minutes from the closed rows.
        let mut by_type: BTreeMap<String, i64> = BTreeMap::new();
        let lines: Vec<&str> = settled.lines().collect();
        for entry in &closed {
            let headline = lines
                .get(entry.line.saturating_sub(1))
                .copied()
                .unwrap_or("");
            let minutes = match crate::native::capture::session_clock(headline)
            {
                crate::native::capture::SessionClock::Worked { minutes }
                | crate::native::capture::SessionClock::OffClock {
                    minutes,
                    ..
                } => minutes as i64,
                crate::native::capture::SessionClock::Placeholder => 0,
            };
            *by_type
                .entry(entry.name.clone().unwrap_or_default())
                .or_insert(0) += minutes;
        }
        assert_eq!(by_type.get("FIX"), Some(&10));
        assert_eq!(by_type.get("READ"), Some(&5));

        // Task attribution: the five READ minutes belong to dev alone.
        let credited = attribute_closed_minutes(
            &vault,
            &settled,
            &vault.path.join("2026/20261216.md"),
        );
        assert_eq!(
            credited.get(&(
                PathBuf::from("dev.md"),
                "ref-claude-reset-support-request".to_string()
            )),
            Some(&5)
        );
        assert!(
            !credited.contains_key(&(
                PathBuf::from("job.md"),
                "ref-paperclip-founding-engineer".to_string()
            )),
            "job earns no minutes"
        );
    }

    /// Attribute each closed row's minutes to the struck task links it
    /// holds, resolving through the staged vault like the close planner.
    fn attribute_closed_minutes(
        vault: &TempVault,
        day_text: &str,
        day_abs: &Path,
    ) -> BTreeMap<(PathBuf, String), i64> {
        use crate::native::capture::{session_clock, SessionClock};
        use crate::native::vault_links::LinkResolution;
        let mut staged = BTreeMap::new();
        staged.insert(day_abs.to_path_buf(), Some(day_text.to_string()));
        let resolver =
            SnapshotCloseVault::from_staged(vault.path.clone(), staged);
        let lines = task_status_hooks::logical_lines(day_text);
        let mut out = BTreeMap::new();
        let Some(section) =
            crate::native::pomodoro::pomodoros_section_range(&lines)
        else {
            return out;
        };
        let model = task_status_hooks::scan_pomodoros(&lines, section);
        for (entry_index, entry) in model.entries.iter().enumerate() {
            if !entry.completed {
                continue;
            }
            let headline = lines.get(entry.line_index).copied().unwrap_or("");
            let minutes = match session_clock(headline) {
                SessionClock::Worked { minutes }
                | SessionClock::OffClock { minutes, .. } => minutes as i64,
                SessionClock::Placeholder => 0,
            };
            for bullet in model
                .bullets
                .iter()
                .filter(|bullet| bullet.entry_index == entry_index)
            {
                for link in &bullet.links {
                    if !link.struck {
                        continue;
                    }
                    if let LinkResolution::Found(path) =
                        resolver.resolve_target(day_abs, &link.reference.target)
                    {
                        let relative = path
                            .strip_prefix(&vault.path)
                            .map(Path::to_path_buf)
                            .unwrap_or(path);
                        *out.entry((
                            relative,
                            link.reference.block_id.clone(),
                        ))
                        .or_insert(0) += minutes;
                    }
                }
            }
        }
        out
    }

    /// Off-clock dev task: `[off:: 5m]`, 10 Worked and the same span.
    #[test]
    fn bug_fixture_off_clock_counts_apart() {
        let vault = TempVault::new();
        let off_task = "- [ ] Read Claude reset support request #task #off ^ref-claude-reset-support-request\n";
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            off_task,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("off-clock fixture settles");
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.clock, "off");
        assert!(settlement
            .day_text
            .contains("- [x] (**1450-1455** [off:: 5m]) — READ\n"));
        let scan = capture_pomodoros::scan(&settlement.day_text);
        let rows = adapt_scan(&settlement.day_text, &scan);
        let span =
            compute(&rows, &DaySpanPolicy::today(today(), 14 * 60 + 53, None));
        assert_eq!(span.tracked.worked, 10);
        assert_eq!(span.tracked.off_clock, 5);
        assert_eq!(span.gaps_minutes, 55);
        let credited = attribute_closed_minutes(
            &vault,
            &settlement.day_text,
            &vault.path.join("2026/20261216.md"),
        );
        assert_eq!(
            credited.get(&(
                PathBuf::from("dev.md"),
                "ref-claude-reset-support-request".to_string()
            )),
            Some(&5)
        );
    }

    /// Settle output is reconcile-stable: ordinary retirement passes twice
    /// with no duplicate and no movement.
    #[test]
    fn settled_day_survives_reconcile_twice() {
        let vault = TempVault::new();
        let (settings, plan, catalog, pre_completed, pre_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &pre_completed,
            &pre_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("bug fixture settles");
        // Post-close world: dev is Done, job is still open.
        let re_completed =
            completed(&[("dev.md", "ref-claude-reset-support-request")]);
        let re_statuses = statuses(&[
            ("dev", "ref-claude-reset-support-request", done("dev.md")),
            (
                "job",
                "ref-paperclip-founding-engineer",
                live("job.md", ' '),
            ),
        ]);
        let first = retire_completed_links(
            &settlement.day_text,
            &re_completed,
            &re_statuses,
            &settings,
        );
        assert!(
            !first.changed,
            "first reconcile pass must not move: {}",
            first.text
        );
        let second = retire_completed_links(
            &first.text,
            &re_completed,
            &re_statuses,
            &settings,
        );
        assert!(
            !second.changed,
            "second reconcile pass must not move: {}",
            second.text
        );
    }

    /// A sole link removes its source placeholder via only-emptied cleanup.
    #[test]
    fn sole_link_removes_source() {
        let vault = TempVault::new();
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
        );
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("sole link settles");
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
            )
        );
    }

    /// Sibling prose keeps the source placeholder alive.
    #[test]
    fn sibling_prose_keeps_source() {
        let vault = TempVault::new();
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - remember the alumni list\n",
        );
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("prose sibling settles");
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "- [ ] () — READ\n",
                "  - remember the alumni list\n",
            )
        );
    }

    /// Child notes move intact with the selected bullet.
    #[test]
    fn child_notes_move_intact() {
        let vault = TempVault::new();
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "    - authored child\n",
            "    continued prose\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("child notes settle");
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "    - authored child\n",
                "    continued prose\n",
                "- [ ] () — READ\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// A simultaneous second completion follows the ordinary fallback even
    /// when the new row files last: it never lands in the fresh row.
    #[test]
    fn simultaneous_second_completion_uses_fallback() {
        let vault = TempVault::new();
        vault.write("job.md", JOB_TASK);
        vault.write(
            "other.md",
            "- [x] Other work #task [completion:: 2026-12-16] ^ref-other\n",
        );
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[]);
        let completed = completed(&[
            ("dev.md", "ref-claude-reset-support-request"),
            ("other.md", "ref-other"),
        ]);
        let link_statuses = statuses(&[
            ("dev", "ref-claude-reset-support-request", done("dev.md")),
            ("other", "ref-other", done("other.md")),
            (
                "job",
                "ref-paperclip-founding-engineer",
                live("job.md", ' '),
            ),
        ]);
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - [[other#^ref-other]]\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("joint completion settles");
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "  - 🍅 ~~[[other#^ref-other]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "- [ ] () — READ\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// Zero with notes consumes the link, keeps notes as text, and never
    /// writes a session.
    #[test]
    fn zero_with_notes_consumes_without_session() {
        let vault = TempVault::new();
        let dev =
            "- [ ] Call them back #task ^ref-claude-reset-support-request\n";
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "    - call them back\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            dev,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            TookAnswer::Zero,
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("zero with notes settles");
        assert_eq!(settlement.disposition, TookDisposition::Consumed);
        assert!(settlement.filed_row.is_none());
        assert_eq!(settlement.day_text.matches("- [x] (").count(), 1);
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [ ] () — READ\n",
                "  - Call them back\n",
                "    - call them back\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// Zero on a sole link removes the emptied placeholder.
    #[test]
    fn zero_sole_link_removes_placeholder() {
        let vault = TempVault::new();
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
        );
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            TookAnswer::Zero,
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("zero sole link settles");
        assert_eq!(settlement.disposition, TookDisposition::Consumed);
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            )
        );
    }

    /// Zero on the already-Done path consumes without a session write.
    #[test]
    fn zero_already_done_consumes() {
        let vault = TempVault::new();
        let done_task = "- [x] Read Claude reset support request #task [completion:: 2026-12-16] ^ref-claude-reset-support-request\n";
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            done_task,
            "2026/20261216.md",
            bug_day(),
            TookMode::AlreadyDoneToday,
            &completed,
            &link_statuses,
            TookAnswer::Zero,
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("already-done zero settles");
        assert_eq!(settlement.disposition, TookDisposition::Consumed);
        assert!(settlement.filed_row.is_none());
        assert_eq!(settlement.day_text.matches("- [x] (").count(), 1);
        assert!(settlement
            .day_text
            .contains("  - [[job#^ref-paperclip-founding-engineer]]\n"));
        assert!(!settlement.day_text.contains("ref-claude-reset-support"));
    }

    /// Already-Done record settles ledger-only: the task text is untouched
    /// and the window follows now, not the close minute.
    #[test]
    fn already_done_record_uses_now_and_leaves_task_text() {
        let vault = TempVault::new();
        let done_task = "- [x] Read Claude reset support request #task [completion:: 2026-12-16] ^ref-claude-reset-support-request\n";
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            done_task,
            "2026/20261216.md",
            bug_day(),
            TookMode::AlreadyDoneToday,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("already-done record settles");
        assert_eq!(settlement.disposition, TookDisposition::Moved);
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.window, "1450-1455");
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "- [ ] () — READ\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// A second settle with no live link cannot add a row.
    #[test]
    fn second_settle_adds_no_row() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let first = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("first settle records");
        let rows_before = first.day_text.matches("- [x] (").count();
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            &first.day_text,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("second settle must refuse");
        assert_eq!(error.as_str(), "no_placeholder_link");
        assert_eq!(rows_before, 2);
    }

    fn overlap_day() -> &'static str {
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1445-1455** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        )
    }

    /// A repair trim applies to the same snapshot before filing.
    #[test]
    fn trim_repairs_overlap_before_filing() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            overlap_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1!"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("trimmed record settles");
        assert_eq!(settlement.trims.len(), 1);
        assert_eq!(settlement.trims[0].line, 3);
        assert_eq!(settlement.trims[0].name, "FIX");
        assert_eq!(settlement.trims[0].taken, 5);
        assert_eq!(settlement.trims[0].remaining, 5);
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [x] (**1445-1450** [t:: 5m]) — FIX\n",
                "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
                "- [x] (**1450-1455** [t:: 5m]) — READ\n",
                "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
                "- [ ] () — READ\n",
                "  - [[job#^ref-paperclip-founding-engineer]]\n",
            )
        );
    }

    /// Without repair the same overlap refuses and the input is unchanged.
    #[test]
    fn overlap_without_repair_refuses() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let day = overlap_day();
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("overlap must refuse");
        assert!(matches!(error, TookSettleError::WindowRefused { .. }));
    }

    /// A retirement failure after trim planning still fails closed: no
    /// partial trim or removal escapes on the caller's text.
    #[test]
    fn retirement_refusal_after_trim_planning_fails_closed() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, _) = bug_inputs(&vault);
        // The link resolves Live instead of Done, so the override cannot
        // retire it even though the window plans and trims cleanly.
        let live_statuses = statuses(&[
            (
                "dev",
                "ref-claude-reset-support-request",
                live("dev.md", ' '),
            ),
            (
                "job",
                "ref-paperclip-founding-engineer",
                live("job.md", ' '),
            ),
        ]);
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            overlap_day(),
            TookMode::OpenClose,
            &completed,
            &live_statuses,
            answer("x=1!"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("live source must fail closed");
        assert_eq!(error.as_str(), "identity_not_retired");
    }

    /// Changed and duplicate sources refuse before anything moves.
    #[test]
    fn changed_and_duplicate_sources_refuse() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        // Struck source: no live link remains.
        let struck = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - ~~[[dev#^ref-claude-reset-support-request]]~~\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            struck,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("struck source must refuse");
        assert_eq!(error.as_str(), "no_placeholder_link");
        // Duplicate source: the link sits under two placeholders.
        let duplicate = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
        );
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            duplicate,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("duplicate source must refuse");
        assert_eq!(error.as_str(), "duplicate_link");
    }

    /// Clock pin files at the gap edge; the end-of-day boundary is valid
    /// and a start before midnight refuses.
    #[test]
    fn clock_pin_and_midnight_boundaries() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let pinned = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1~1355"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("clock pin settles");
        let filed = pinned.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.window, "1355-1400");
        assert!(pinned
            .day_text
            .contains("- [x] (**1355-1400** [t:: 5m]) — READ\n"));

        let open_only = concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        let edge = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            open_only,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(23, 57),
        )
        .expect("end-of-day edge settles");
        assert_eq!(
            edge.filed_row.as_ref().expect("filed row").window,
            "2355-0000"
        );

        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            open_only,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=2"),
            &settings,
            &plan,
            &catalog,
            at(0, 2),
        )
        .expect_err("pre-midnight start must refuse");
        assert!(matches!(error, TookSettleError::WindowRefused { .. }));
    }

    /// Eligibility and window planning stay independently callable for
    /// previews: the compose step only consumes their outputs.
    #[test]
    fn previews_stay_independently_callable() {
        let vault = TempVault::new();
        let task_path = vault.write("dev.md", DEV_TASK);
        let day_path = vault.write("2026/20261216.md", bug_day());
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[]);
        let mut staged = BTreeMap::new();
        staged.insert(task_path.clone(), Some(DEV_TASK.to_string()));
        staged.insert(day_path.clone(), Some(bug_day().to_string()));
        let staged_vault =
            SnapshotCloseVault::from_staged(vault.path.clone(), staged);
        let eligible = check_eligibility(
            &staged_vault,
            &task_path,
            TookEligibilityInput {
                identity: TookIdentity {
                    path: PathBuf::from("dev.md"),
                    block_id: "ref-claude-reset-support-request".to_string(),
                },
                task_contents: DEV_TASK,
                day: Some(TookDay {
                    path: &day_path,
                    contents: bug_day(),
                }),
                settings: &settings,
                plan: &plan,
                catalog: &catalog,
                today: today(),
                now: at(14, 53),
                mode: TookMode::OpenClose,
            },
        )
        .expect("preview eligibility");
        assert_eq!(eligible.name.as_deref(), Some("READ"));
        let TookAnswer::Past(parsed) = answer("x=1") else {
            panic!("expected past answer");
        };
        let placement =
            plan_member(&parsed, bug_day(), today(), at(14, 53), &[])
                .expect("preview window planning");
        assert_eq!(placement.window.range_text, "1450-1455");
        assert!(placement.trims.is_empty());
    }

    /// Name-gate tests run under a vault-local config so the configured-type
    /// check is deterministic on any machine.
    fn config_guard(vault: &TempVault) -> crate::native::env::TestEnvGuard {
        let config =
            vault.write("config.yml", "themes:\n  READ: auto\n  FIX: auto\n");
        crate::native::env::TestEnvGuard::set(&[(
            "BOB_CONFIG_FILE",
            Some(config.as_os_str()),
        )])
    }

    /// A supplied name matching the task's worked type starts the row; a
    /// mismatched valid name is substituted by the worked type, per the
    /// `settle_closed` rule the planner shares with ordinary closes.
    #[test]
    fn supplied_name_follows_worked_type() {
        let vault = TempVault::new();
        let _guard = config_guard(&vault);
        vault.write("job.md", JOB_TASK);
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[("read", "READ"), ("fix", "FIX")]);
        let completed =
            completed(&[("dev.md", "ref-claude-reset-support-request")]);
        let link_statuses = statuses(&[
            ("dev", "ref-claude-reset-support-request", done("dev.md")),
            (
                "job",
                "ref-paperclip-founding-engineer",
                live("job.md", ' '),
            ),
        ]);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=read1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("matching name settles");
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.name, "READ");
        assert!(settlement
            .day_text
            .contains("- [x] (**1450-1455** [t:: 5m]) — READ\n"));
        // A valid but mismatched name loses to the worked type.
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=fix1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("mismatched name settles");
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.name, "READ");
    }

    /// A supplied name outside the configured types is refused.
    #[test]
    fn supplied_unknown_name_is_refused() {
        let vault = TempVault::new();
        let _guard = config_guard(&vault);
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let error = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            bug_day(),
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=nope1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect_err("unknown name must refuse");
        assert_eq!(error.as_str(), "name_not_configured");
    }

    /// An unnamed source still names its row from the typed task under it.
    #[test]
    fn unnamed_source_keeps_typed_task_type() {
        let vault = TempVault::new();
        let typed =
            "- [ ] #task Work item [type:: CODE] ^ref-claude-reset-support-request\n";
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
            "- [ ] ()\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  - [[job#^ref-paperclip-founding-engineer]]\n",
        );
        vault.write("job.md", JOB_TASK);
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[("code", "Code")]);
        let completed =
            completed(&[("dev.md", "ref-claude-reset-support-request")]);
        let link_statuses = statuses(&[
            ("dev", "ref-claude-reset-support-request", done("dev.md")),
            (
                "job",
                "ref-paperclip-founding-engineer",
                live("job.md", ' '),
            ),
        ]);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            typed,
            "2026/20261216.md",
            day,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("unnamed typed source settles");
        assert_eq!(settlement.source_name, None);
        let filed = settlement.filed_row.as_ref().expect("filed row");
        assert_eq!(filed.name, "Code");
        assert!(settlement
            .day_text
            .contains("- [x] (**1450-1455** [t:: 5m]) — Code\n"));
    }
}
