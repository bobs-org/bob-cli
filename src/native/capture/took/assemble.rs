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
//!   `set_ledger_clock`. Zero skips time planning. It retires `Join` into
//!   the running timer that ordinary retirement would pick, else `Consume`.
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
    check_eligibility,
    timer::{zero_plan, JoinTarget},
    TookDay, TookEligibilityInput, TookEligible, TookIdentity, TookMode,
    TookRefusal,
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

/// The capture batch's view of the ledger and linked notes at the point the
/// close settles. `completed` and `link_statuses` intentionally retain the
/// absolute paths produced by the capture planner; `settle_took` normalizes
/// all of them together at this boundary before comparing identities.
pub(crate) struct TookCaptureState {
    pub(crate) completed: BTreeSet<(PathBuf, String)>,
    pub(crate) link_statuses: BTreeMap<RawReference, LinkStatus>,
    pub(crate) staged_overlay: BTreeMap<PathBuf, Option<String>>,
}

/// Adapt the real capture planner's staged inputs for the identity-scoped
/// engine. Link resolution must see the absolute completion set first, just
/// as ordinary capture retirement does; identity normalization happens only
/// when Took consumes the result.
pub(crate) fn took_capture_state(
    bob_dir: &Path,
    planner: &super::super::batch::CaptureBatchPlanner,
    day_file: &Path,
    completed: &BTreeSet<(PathBuf, String)>,
) -> TookCaptureState {
    let link_statuses = super::super::task_complete::compute_link_statuses(
        bob_dir, planner, day_file, completed,
    );
    TookCaptureState {
        completed: completed.clone(),
        link_statuses,
        staged_overlay: planner.staged_snapshot(),
    }
}

/// A parsed Took answer: `0` records no new session, otherwise the duration part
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
    /// Resolved links, completions, and the full staged note overlay from
    /// the capture batch planner. The already-Done path carries only the
    /// selected identity in `completed`.
    pub(crate) capture: &'a TookCaptureState,
    pub(crate) answer: TookAnswer,
    /// `--expect-took-zero`: the previewed guard that `0` must still match.
    pub(crate) expect_zero: Option<&'a str>,
    /// Windows already recorded in this batch for same-batch guards.
    pub(crate) recorded_windows: &'a [(i64, i64)],
}

/// How the selected link left the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TookDisposition {
    Moved,
    Consumed,
    /// `0` moved the link under the running timer.
    Joined,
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
    /// Rewritten headline bytes, so block tracking can pin `after` by
    /// text search instead of the line map (mirrors `x=` trim refs).
    pub(crate) new_headline: String,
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
    /// Original placeholder headline coordinate and ordinal, distinct from
    /// the task line and the moved bullet's zero-based range.
    pub(crate) source_placeholder_line: usize,
    pub(crate) source_placeholder_ordinal: usize,
    pub(crate) filed_row: Option<TookFiledRow>,
    /// The running Pomodoro that took the link, as named before the join.
    pub(crate) joined: Option<JoinTarget>,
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
    /// `0` no longer does what the preview said.
    ZeroChanged { label: String },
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
            Self::ZeroChanged { .. } => "took_zero_changed",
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
    let completed =
        normalize_completed(input.bob_dir, &input.capture.completed);
    let link_statuses =
        normalize_link_statuses(input.bob_dir, &input.capture.link_statuses);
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
            mode: input.mode,
        },
    )
    .map_err(TookSettleError::Ineligible)?;

    match &input.answer {
        TookAnswer::Zero => {
            settle_zero(input, &eligible, &completed, &link_statuses)
        }
        TookAnswer::Past(spec) => {
            settle_record(input, &eligible, spec, &completed, &link_statuses)
        }
    }
}

fn normalize_completed(
    bob_dir: &Path,
    completed: &BTreeSet<(PathBuf, String)>,
) -> BTreeSet<(PathBuf, String)> {
    completed
        .iter()
        .map(|(path, block_id)| {
            (super::vault_relative(bob_dir, path), block_id.clone())
        })
        .collect()
}

fn normalize_link_statuses(
    bob_dir: &Path,
    statuses: &BTreeMap<RawReference, LinkStatus>,
) -> BTreeMap<RawReference, LinkStatus> {
    statuses
        .iter()
        .map(|(reference, status)| {
            let normalized = match status {
                LinkStatus::Done { path } => LinkStatus::Done {
                    path: super::vault_relative(bob_dir, path),
                },
                LinkStatus::Live { path, status } => LinkStatus::Live {
                    path: super::vault_relative(bob_dir, path),
                    status: *status,
                },
                LinkStatus::Canceled { path, status, text } => {
                    LinkStatus::Canceled {
                        path: super::vault_relative(bob_dir, path),
                        status: *status,
                        text: text.clone(),
                    }
                }
            };
            (reference.clone(), normalized)
        })
        .collect()
}

fn staged_snapshot(
    input: &TookSettleInput<'_>,
) -> BTreeMap<PathBuf, Option<String>> {
    let mut staged = input.capture.staged_overlay.clone();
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
    completed: &BTreeSet<(PathBuf, String)>,
    link_statuses: &BTreeMap<RawReference, LinkStatus>,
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
        completed,
        link_statuses,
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
    let day_text = preserve_final_newline(input.day_contents, agreed);
    let trims = placement
        .trims
        .iter()
        .map(|trim| TookTrimInfo {
            line: trim.line,
            name: trim.name.clone(),
            taken: trim.taken,
            remaining: trim.remaining,
            clock: trim.clock.clone(),
            new_headline: trim.new_headline.clone(),
        })
        .collect();
    Ok(TookSettlement {
        day_text,
        retirement,
        disposition: TookDisposition::Moved,
        source_line: fresh.bullet_range.start + 1,
        source_name: fresh.name.clone(),
        source_placeholder_line: fresh.ledger_line,
        source_placeholder_ordinal: fresh.placeholder_ordinal,
        filed_row: Some(TookFiledRow {
            line: headline_index + 1,
            name: row_name,
            clock: clock.to_string(),
            minutes: placement.window.minutes,
            window: placement.window.range_text.clone(),
        }),
        joined: None,
        trims,
    })
}

/// Preserve whether the original daily note ended with a line terminator.
/// Removing the source link can otherwise expose the preceding placeholder's
/// newline as a new final newline when the selected link was the last line.
fn preserve_final_newline(original: &str, mut postimage: String) -> String {
    let original_has_final_newline = original.ends_with('\n');
    let postimage_has_final_newline = postimage.ends_with('\n');
    if original_has_final_newline == postimage_has_final_newline {
        return postimage;
    }

    if original_has_final_newline {
        if original.contains("\r\n") {
            postimage.push_str("\r\n");
        } else {
            postimage.push('\n');
        }
    } else {
        while postimage.ends_with('\n') {
            postimage.pop();
            if postimage.ends_with('\r') {
                postimage.pop();
            }
        }
    }
    postimage
}

fn settle_zero(
    input: &TookSettleInput<'_>,
    eligible: &TookEligible,
    completed: &BTreeSet<(PathBuf, String)>,
    link_statuses: &BTreeMap<RawReference, LinkStatus>,
) -> Result<TookSettlement, TookSettleError> {
    // Zero skips time planning entirely. The plan reads the same staged day
    // as the offer, so an unchanged ledger gives the previewed guard.
    let zero = zero_plan(
        &super::vault_relative(input.bob_dir, input.day_path),
        input.day_contents,
        input.now,
    );
    if input
        .expect_zero
        .is_some_and(|expected| expected != zero.guard)
    {
        return Err(TookSettleError::ZeroChanged { label: zero.label });
    }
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
        destination: match &zero.join {
            Some(target) => TookRetirementDestination::Join {
                entry_line: target.entry_line,
            },
            None => TookRetirementDestination::Consume { clean_text },
        },
    };
    let retirement = retire_completed_links_with_override(
        input.day_contents,
        completed,
        link_statuses,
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
        disposition: if zero.join.is_some() {
            TookDisposition::Joined
        } else {
            TookDisposition::Consumed
        },
        source_line: eligible.bullet_range.start + 1,
        source_name: eligible.name.clone(),
        source_placeholder_line: eligible.ledger_line,
        source_placeholder_ordinal: eligible.placeholder_ordinal,
        filed_row: None,
        joined: zero.join,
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
    let mut staged = input
        .capture
        .staged_overlay
        .iter()
        .filter_map(|(path, contents)| {
            contents
                .as_ref()
                .map(|contents| (path.clone(), contents.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    staged.insert(day_relative.clone(), filed.to_string());
    staged.insert(input.day_path.to_path_buf(), filed.to_string());
    let mut lookup = SnapshotTaskTypeLookup::with_context(
        input.bob_dir,
        &day_relative,
        filed,
        staged,
        Some(input.catalog.clone()),
        input.plan.clone(),
        input.settings.clone(),
    );
    let sources = input.catalog.theme_sources();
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
        capture_pomodoros::{self, PomodoroState},
        day_span::{
            adapter::adapt_scan,
            compute::{compute, DaySpanPolicy},
        },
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
        let mut staged_overlay = BTreeMap::new();
        staged_overlay
            .insert(task_path.clone(), Some(task_contents.to_string()));
        staged_overlay.insert(day_path.clone(), Some(day_contents.to_string()));
        let capture = TookCaptureState {
            completed: completed.clone(),
            link_statuses: link_statuses.clone(),
            staged_overlay,
        };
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
            capture: &capture,
            answer,
            expect_zero: None,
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

    #[test]
    fn staged_capture_adapter_uses_absolute_paths_and_full_overlay() {
        use super::super::super::batch::CaptureBatchPlanner;

        let vault = TempVault::new();
        let dev_pre = concat!(
            "---\n",
            "type: [[article]]\n",
            "parent: [[dev-home]]\n",
            "---\n",
            "- [ ] Read Claude reset support request #task ^dev-id\n",
        );
        let dev_post = concat!(
            "---\n",
            "type: [[article]]\n",
            "parent: [[dev-home]]\n",
            "---\n",
            "- [x] Read Claude reset support request #task ",
            "[completion:: 2026-12-16] [closed_at:: 1453] ^dev-id\n",
        );
        let job_disk = concat!(
            "---\n",
            "type: [[article]]\n",
            "parent: [[job-home]]\n",
            "---\n",
            "- [ ] Paperclip founding engineer role #task ^job-id\n",
        );
        let job_staged = job_disk.to_string();
        let second = "- [x] Second close #task ^second-id\n";
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[fix#^prior]]~~\n",
            "- [ ] () — READ\n",
            "  - [[dev#^dev-id]]\n",
            "  - [[job#^job-id]]\n",
            "- [ ] () — OTHER\n",
            "  - [[second#^second-id]]\n",
        );
        let dev_home_disk =
            "---\ntype: [[project]]\ntask_type: FIX\noffclock: false\n---\n";
        let dev_home_staged =
            "---\ntype: [[project]]\ntask_type: READ\noffclock: true\n---\n";
        let job_home_disk = "---\ntype: [[project]]\ntask_type: READ\n---\n";
        let job_home_staged = "---\ntype: [[project]]\ntask_type: BUILD\n---\n";

        let dev_path = vault.write("dev.md", dev_post);
        let job_path = vault.write("job.md", job_disk);
        let second_path = vault.write("second.md", second);
        let day_path = vault.write("2026/20261216.md", day);
        let dev_home_path = vault.write("dev-home.md", dev_home_disk);
        let job_home_path = vault.write("job-home.md", job_home_disk);
        let mut planner = CaptureBatchPlanner::default();
        planner.stage(&dev_path, dev_post.to_string()).unwrap();
        planner.stage(&job_path, job_staged).unwrap();
        planner.stage(&day_path, day.to_string()).unwrap();
        planner
            .stage(&dev_home_path, dev_home_staged.to_string())
            .unwrap();
        planner
            .stage(&job_home_path, job_home_staged.to_string())
            .unwrap();
        let completed = BTreeSet::from([
            (dev_path.clone(), "dev-id".to_string()),
            (second_path.clone(), "second-id".to_string()),
        ]);
        let capture =
            took_capture_state(&vault.path, &planner, &day_path, &completed);
        assert!(matches!(
            capture.link_statuses.get(&reference("dev", "dev-id")),
            Some(LinkStatus::Done { path }) if path == &dev_path
        ));
        assert!(matches!(
            capture.link_statuses.get(&reference("job", "job-id")),
            Some(LinkStatus::Live { path, .. }) if path == &job_path
        ));

        let settings = settings();
        let plan = PlanConfig::default();
        let catalog =
            catalog(&[("read", "READ"), ("build", "BUILD"), ("fix", "FIX")]);
        let settlement = settle_took(&TookSettleInput {
            bob_dir: &vault.path,
            identity: TookIdentity {
                path: PathBuf::from("dev.md"),
                block_id: "dev-id".to_string(),
            },
            task_path: &dev_path,
            task_contents: dev_pre,
            day_path: &day_path,
            day_contents: day,
            settings: &settings,
            plan: &plan,
            catalog: &catalog,
            today: today(),
            now: at(14, 53),
            mode: TookMode::OpenClose,
            capture: &capture,
            answer: answer("x=1"),
            expect_zero: None,
            recorded_windows: &[],
        })
        .expect("absolute capture identities settle through the Took adapter");

        let filed = settlement.filed_row.as_ref().expect("fresh row");
        assert_eq!(filed.name, "READ", "staged inherited type wins over disk");
        assert_eq!(filed.clock, "off", "staged inherited clock wins over disk");
        assert_eq!(settlement.source_placeholder_line, 5);
        assert_eq!(settlement.source_placeholder_ordinal, 1);
        assert!(settlement
            .day_text
            .contains("- [ ] () — BUILD\n  - [[job#^job-id]]\n"));
        assert!(settlement.day_text.contains(
            "- [x] (**1450-1455** [off:: 5m]) — READ\n  - 🍅 ~~[[dev#^dev-id]]~~\n"
        ));
        assert!(settlement.day_text.contains(
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n  - ~~[[fix#^prior]]~~\n  - 🍅 ~~[[second#^second-id]]~~\n"
        ));
        assert_eq!(
            settlement
                .day_text
                .matches("🍅 ~~[[dev#^dev-id]]~~")
                .count(),
            1
        );
        assert!(!settlement.day_text.contains("🍅 ~~[[job#^job-id]]~~"));
    }

    const REPEATED_READ_PLACEHOLDERS: &str = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] () — READ\n",
        "- [ ] () — READ\n",
        "  - [[dev#^ref-claude-reset-support-request]]\n",
        "  remember the alumni list\n",
    );

    #[test]
    fn past_record_keeps_entire_same_named_source_entry_with_prose() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            REPEATED_READ_PLACEHOLDERS,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            answer("x=1"),
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("past record settles");

        assert_eq!(settlement.source_line, 5);
        assert_eq!(settlement.source_placeholder_line, 4);
        assert_eq!(settlement.source_placeholder_ordinal, 1);
        assert!(settlement.day_text.contains(
            "- [ ] () — READ\n- [ ] () — READ\n  remember the alumni list\n"
        ));
        assert!(settlement.day_text.contains(
            "- [x] (**1450-1455** [t:: 5m]) — READ\n  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n"
        ));
        assert!(settlement
            .day_text
            .contains("- [ ] () — READ\n  remember the alumni list\n"));
        assert!(!settlement
            .day_text
            .contains("  - [[dev#^ref-claude-reset-support-request]]"));
        assert!(settlement.retirement.removed_placeholders.is_empty());
    }

    #[test]
    fn same_named_placeholder_removal_reports_original_line_after_shift() {
        let vault = TempVault::new();
        vault.write("sase.md", "- [x] Other completed task #task ^other\n");
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[]);
        let completed = completed(&[
            ("dev.md", "ref-claude-reset-support-request"),
            ("sase.md", "other"),
        ]);
        let link_statuses = statuses(&[
            ("dev", "ref-claude-reset-support-request", done("dev.md")),
            ("sase", "other", done("sase.md")),
        ]);
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
            "  - ~~[[fix#^prior]]~~\n",
            "- [ ] () — READ\n",
            "  - [[sase#^other]]\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "  remember the alumni list\n",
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
        .expect("selected identity settles while other completion falls back");

        assert_eq!(settlement.source_placeholder_line, 7);
        assert_eq!(settlement.source_placeholder_ordinal, 2);
        assert_eq!(settlement.retirement.removed_placeholders.len(), 1);
        assert_eq!(
            settlement.retirement.removed_placeholders[0].line_number,
            5
        );
        assert!(settlement.day_text.contains("remember the alumni list"));
        assert!(settlement.day_text.contains(
            "- [x] (**1345-1355** [t:: 10m]) — FIX\n  - ~~[[fix#^prior]]~~\n  - 🍅 ~~[[sase#^other]]~~\n"
        ));
        assert!(settlement.day_text.contains(
            "- [x] (**1450-1455** [t:: 5m]) — READ\n  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n"
        ));
    }

    #[test]
    fn zero_keeps_entire_same_named_source_entry_with_prose() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        let settlement = settle_fixture(
            &vault,
            "dev.md",
            "ref-claude-reset-support-request",
            DEV_TASK,
            "2026/20261216.md",
            REPEATED_READ_PLACEHOLDERS,
            TookMode::OpenClose,
            &completed,
            &link_statuses,
            TookAnswer::Zero,
            &settings,
            &plan,
            &catalog,
            at(14, 53),
        )
        .expect("zero consumes the selected link");

        assert_eq!(settlement.disposition, TookDisposition::Consumed);
        assert!(settlement.filed_row.is_none());
        assert_eq!(settlement.source_placeholder_line, 4);
        assert_eq!(settlement.source_placeholder_ordinal, 1);
        assert_eq!(
            settlement.day_text,
            concat!(
                "## Pomodoros\n",
                "\n",
                "- [ ] () — READ\n",
                "- [ ] () — READ\n",
                "  remember the alumni list\n",
            )
        );
        assert!(settlement.retirement.removed_placeholders.is_empty());
    }

    #[test]
    fn already_done_zero_keeps_children_and_retry_refuses_without_writes() {
        use super::super::super::batch::CaptureBatchPlanner;

        let vault = TempVault::new();
        let task = concat!(
            "- [x] Read Claude reset support request #task ",
            "[completion:: 2026-12-16] [closed_at:: 1451] ",
            "^ref-claude-reset-support-request\n",
        );
        let day = concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] () — READ\n",
            "  - [[dev#^ref-claude-reset-support-request]]\n",
            "    - remember the alumni list\n",
        );
        let task_path = vault.write("dev.md", task);
        let day_path = vault.write("2026/20261216.md", day);
        let completed = BTreeSet::from([(
            task_path.clone(),
            "ref-claude-reset-support-request".to_string(),
        )]);
        let mut planner = CaptureBatchPlanner::default();
        planner.stage(&task_path, task.to_string()).unwrap();
        planner.stage(&day_path, day.to_string()).unwrap();
        let capture =
            took_capture_state(&vault.path, &planner, &day_path, &completed);
        let (settings, plan, catalog, _, _) = bug_inputs(&vault);
        let input = TookSettleInput {
            bob_dir: &vault.path,
            identity: TookIdentity {
                path: PathBuf::from("dev.md"),
                block_id: "ref-claude-reset-support-request".to_string(),
            },
            task_path: &task_path,
            task_contents: task,
            day_path: &day_path,
            day_contents: day,
            settings: &settings,
            plan: &plan,
            catalog: &catalog,
            today: today(),
            now: at(14, 53),
            mode: TookMode::AlreadyDoneToday,
            capture: &capture,
            answer: TookAnswer::Zero,
            expect_zero: None,
            recorded_windows: &[],
        };
        let settlement =
            settle_took(&input).expect("already-Done zero settles");
        assert_eq!(settlement.disposition, TookDisposition::Consumed);
        assert!(settlement.filed_row.is_none());
        assert!(settlement.day_text.contains(
            "  - Read Claude reset support request\n    - remember the alumni list\n"
        ));
        assert_eq!(
            std::fs::read_to_string(&task_path).unwrap(),
            task,
            "ledger-only settlement must not write the task note or close minute"
        );

        let mut retry_planner = CaptureBatchPlanner::default();
        retry_planner.stage(&task_path, task.to_string()).unwrap();
        retry_planner
            .stage(&day_path, settlement.day_text.clone())
            .unwrap();
        let retry_capture = took_capture_state(
            &vault.path,
            &retry_planner,
            &day_path,
            &completed,
        );
        let retry_input = TookSettleInput {
            capture: &retry_capture,
            day_contents: &settlement.day_text,
            ..input
        };
        let refusal = settle_took(&retry_input)
            .expect_err("retry has no live dedicated source");
        assert_eq!(refusal.as_str(), "no_placeholder_link");
        assert_eq!(
            std::fs::read_to_string(&day_path).unwrap(),
            day,
            "a refused retry must leave the caller's vault files untouched"
        );
    }

    #[test]
    fn whole_settle_preserves_crlf_and_missing_final_newline() {
        let vault = TempVault::new();
        let (settings, plan, catalog, completed, link_statuses) =
            bug_inputs(&vault);
        for (label, day, crlf, final_newline) in [
            (
                "CRLF",
                concat!(
                    "## Pomodoros\r\n",
                    "\r\n",
                    "- [ ] () — READ\r\n",
                    "  - [[dev#^ref-claude-reset-support-request]]",
                ),
                true,
                false,
            ),
            (
                "LF",
                concat!(
                    "## Pomodoros\n",
                    "\n",
                    "- [ ] () — READ\n",
                    "  - [[dev#^ref-claude-reset-support-request]]\n",
                ),
                false,
                true,
            ),
        ] {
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
            .unwrap_or_else(|error| panic!("{label} settle: {error:?}"));
            if crlf {
                let normalized = settlement.day_text.replace("\r\n", "");
                assert!(
                    !normalized.contains('\n'),
                    "{label} postimage must retain CRLF: {:?}",
                    settlement.day_text
                );
            }
            assert_eq!(
                settlement.day_text.ends_with('\n'),
                final_newline,
                "{label} final newline: {:?}",
                settlement.day_text
            );
        }
    }

    #[test]
    fn daily_note_task_keeps_preclose_facts_with_postclose_ledger() {
        use super::super::super::batch::CaptureBatchPlanner;

        let vault = TempVault::new();
        let preclose = concat!(
            "## Tasks\n",
            "- [ ] Read this day's plan #task [type:: READ] ^daily-task\n",
            "\n",
            "## Pomodoros\n",
            "\n",
            "- [ ] () — READ\n",
            "  - [[#^daily-task]]\n",
        );
        let postclose = concat!(
            "## Tasks\n",
            "- [x] Read this day's plan #task [type:: READ] ",
            "[completion:: 2026-12-16] [closed_at:: 1453] ^daily-task\n",
            "\n",
            "## Pomodoros\n",
            "\n",
            "- [ ] () — READ\n",
            "  - [[#^daily-task]]\n",
            "  - [[job#^job-id]]\n",
        );
        let day_path = vault.write("2026/20261216.md", postclose);
        let job_path = vault.write("job.md", JOB_TASK);
        let mut planner = CaptureBatchPlanner::default();
        planner.stage(&day_path, postclose.to_string()).unwrap();
        planner.stage(&job_path, JOB_TASK.to_string()).unwrap();
        let completed =
            BTreeSet::from([(day_path.clone(), "daily-task".to_string())]);
        let capture =
            took_capture_state(&vault.path, &planner, &day_path, &completed);
        let settings = settings();
        let plan = PlanConfig::default();
        let catalog = catalog(&[("read", "READ")]);
        let settlement = settle_took(&TookSettleInput {
            bob_dir: &vault.path,
            identity: TookIdentity {
                path: PathBuf::from("2026/20261216.md"),
                block_id: "daily-task".to_string(),
            },
            task_path: &day_path,
            task_contents: preclose,
            day_path: &day_path,
            day_contents: postclose,
            settings: &settings,
            plan: &plan,
            catalog: &catalog,
            today: today(),
            now: at(14, 53),
            mode: TookMode::OpenClose,
            capture: &capture,
            answer: answer("x=1"),
            expect_zero: None,
            recorded_windows: &[],
        })
        .expect("same-note task settles against post-close staged ledger");

        assert_eq!(settlement.source_line, 7);
        assert!(settlement.day_text.contains(
            "- [x] (**1450-1455** [t:: 5m]) — READ\n  - 🍅 ~~[[#^daily-task]]~~\n"
        ));
        assert!(settlement
            .day_text
            .contains("- [ ] () — READ\n  - [[job#^job-id]]\n"));
        assert!(settlement.day_text.contains("[closed_at:: 1453]"));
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

        // Production per-session credit splits links by resolved identity.
        let resolver = crate::native::pomodoro_homes::HomeResolver::new(
            crate::native::pomodoro_homes::DiskHomeSource::new(
                vault.path.clone(),
            ),
        );
        let read_row = closed
            .iter()
            .find(|entry| entry.name.as_deref() == Some("READ"))
            .expect("Took READ row");
        let links = crate::native::pomodoro_homes::counted_session_links(
            &settled,
            read_row.line.saturating_sub(1),
        );
        let credited =
            crate::native::pomodoro_homes::closed_session_task_credit(
                &links,
                5,
                Path::new("2026/20261216.md"),
                &resolver,
            )
            .expect("resolved task credit");
        assert_eq!(
            credited.get("dev.md#^ref-claude-reset-support-request"),
            Some(&5)
        );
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
        let resolver = crate::native::pomodoro_homes::HomeResolver::new(
            crate::native::pomodoro_homes::DiskHomeSource::new(
                vault.path.clone(),
            ),
        );
        let read_row = scan
            .entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some("READ"))
            .expect("Took READ row");
        let links = crate::native::pomodoro_homes::counted_session_links(
            &settlement.day_text,
            read_row.line.saturating_sub(1),
        );
        let credited =
            crate::native::pomodoro_homes::closed_session_task_credit(
                &links,
                5,
                Path::new("2026/20261216.md"),
                &resolver,
            )
            .expect("resolved off-clock task credit");
        assert_eq!(
            credited.get("dev.md#^ref-claude-reset-support-request"),
            Some(&5)
        );
    }

    /// Production reconcile is stable twice over a fully settled ledger:
    /// the no-override path keeps its ordinary dedupe setting and leaves the
    /// Took row, its sole marked link, and the surviving successor in place.
    #[test]
    fn settled_day_survives_production_reconcile_twice() {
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
        let day_path = vault.write("2026/20261216.md", &settlement.day_text);
        vault.write("dev.md", DEV_TASK.replace("[ ]", "[x]").as_str());
        vault.write("job.md", JOB_TASK);
        vault.write(
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            concat!(
                "{\n",
                "  \"globalFilter\": \"#task\",\n",
                "  \"statusSettings\": {\n",
                "    \"coreStatuses\": [\n",
                "      {\"symbol\":\" \",\"name\":\"Ready\",\"type\":\"TODO\"},\n",
                "      {\"symbol\":\"x\",\"name\":\"Done\",\"type\":\"DONE\"}\n",
                "    ],\n",
                "    \"customStatuses\": [\n",
                "      {\"symbol\":\"*\",\"name\":\"Next\",\"type\":\"ON_HOLD\"},\n",
                "      {\"symbol\":\"?\",\"name\":\"Blocked\",\"type\":\"ON_HOLD\"},\n",
                "      {\"symbol\":\"/\",\"name\":\"In Progress\",\"type\":\"IN_PROGRESS\"},\n",
                "      {\"symbol\":\"-\",\"name\":\"Canceled\",\"type\":\"CANCELLED\"}\n",
                "    ]\n",
                "  }\n",
                "}\n",
            ),
        );
        let state_dir = vault.path.join(".state");
        let config_dir = vault.path.join(".config");
        let cache_dir = vault.path.join(".cache");
        std::fs::create_dir_all(&state_dir).expect("isolated state dir");
        std::fs::create_dir_all(&config_dir).expect("isolated config dir");
        std::fs::create_dir_all(&cache_dir).expect("isolated cache dir");
        let config_path = vault.write("config.yml", "");
        let lock = state_dir.join("bob_sync.lock");
        let _env = crate::native::env::TestEnvGuard::set(&[
            ("BOB_NOW", Some(std::ffi::OsStr::new("2026-12-16 15:00"))),
            ("BOB_DAY_FILE", Some(day_path.as_os_str())),
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("XDG_STATE_HOME", Some(state_dir.as_os_str())),
            ("XDG_CONFIG_HOME", Some(config_dir.as_os_str())),
            ("XDG_CACHE_HOME", Some(cache_dir.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config_path.as_os_str())),
        ]);
        let args = vec![
            std::ffi::OsString::from("--bob-dir"),
            vault.path.as_os_str().to_os_string(),
            std::ffi::OsString::from("--retry-timeout"),
            std::ffi::OsString::from("0"),
        ];
        let mut first_reconcile = None;
        for pass in 1..=2 {
            assert_eq!(
                task_status_hooks::run(args.clone()),
                0,
                "production reconcile pass {pass} succeeds"
            );
            let actual = fs::read_to_string(&day_path).unwrap();
            if let Some(first) = &first_reconcile {
                assert_eq!(
                    actual, *first,
                    "pass {pass} changed the reconciled ledger"
                );
            } else {
                first_reconcile = Some(actual.clone());
            }
            assert_eq!(
                actual
                    .matches("🍅 ~~[[dev#^ref-claude-reset-support-request]]~~")
                    .count(),
                1,
                "the selected link stays in exactly one Took row"
            );
            assert!(actual.contains(
                "- [ ] () — READ\n  - [[job#^ref-paperclip-founding-engineer]]\n"
            ));
        }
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
