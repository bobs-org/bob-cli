//! Gap Note offers on capture, `-g/--gap-note`, and covered warnings.
//!
//! Contract: `docs/gap-notes.md` (Capture) and `docs/capture.md`
//! (Filling gaps). The offer engine stays pure; this module classifies
//! each item's ledger gesture, stages `-g` into the same batch, and
//! attaches additive `gap_note` JSON plus `gap_note_covered` warnings.

use chrono::Timelike;
use serde::Serialize;

use super::{
    batch::StagedTextFile, CaptureError, CaptureItemResult, CaptureRequest,
    CaptureWarning, PlannedCaptureBatch, StructuredCaptureWarning,
};
use crate::native::config::{self, NotePrompt};
use crate::native::day_span::adapter::adapt_contents;
use crate::native::day_span::compute::{compute, DaySpan, DaySpanPolicy};
use crate::native::day_span::interval;
use crate::native::env as bob_env;
use crate::native::gap_notes::follow::{self, FollowMove, FollowScope};
use crate::native::gap_notes::join::{self, Join};
use crate::native::gap_notes::offer::{
    self, format_colon, GapNoteOffer, Gesture,
};
use crate::native::gap_notes::parse::{
    parse_all_sections, GapNoteRow, GapRowKind,
};
use crate::native::gap_notes::sync::{self, SyncSettings};
use crate::native::gap_notes::write;
use crate::native::pomodoro;

/// One Gap Note follow the capture's own write caused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapNoteMovedJson {
    pub(crate) from: String,
    pub(crate) at: String,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) minutes: i64,
    pub(crate) open: bool,
}

/// Additive capture JSON for one Gap Note offer, optional write, and
/// optional follows.
///
/// Omitted from the envelope when `offer`, `written`, and `moved` are
/// all empty so existing goldens stay byte-identical. When present,
/// `offer` and `written` are always serialized (`offer` may be JSON
/// null); `moved` is omitted when empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CaptureGapNoteJson {
    pub(crate) threshold_minutes: i64,
    pub(crate) offer: Option<GapNoteOffer>,
    pub(crate) written: Option<GapNoteWrittenJson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) moved: Vec<GapNoteMovedJson>,
}

/// The note `-g` staged into this capture's batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapNoteWrittenJson {
    pub(crate) at: String,
    pub(crate) text: String,
    pub(crate) line: usize,
}

/// Join used by the `x=~` picker to suffix whole-gap rows.
pub(crate) struct PickerNotes {
    join: Join,
}

/// Stage `-g/--gap-note` into the planned day postimage. No-op when the
/// flag is omitted. Refuses `gap_note_unasked` when the batch has no
/// offer, including `gaps.note_prompt: off`.
pub(super) fn stage_gap_note(
    batch: &mut PlannedCaptureBatch,
    request: &CaptureRequest,
) -> Result<Option<GapNoteWrittenJson>, CaptureError> {
    let Some(text) = request.gap_note.as_deref() else {
        return Ok(None);
    };
    let Some(offer) = offer_from_batch(batch, request.bob_dir.as_path()) else {
        return Err(unasked());
    };
    let pin = pin_from_offer(&offer).ok_or_else(unasked)?;
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let Some(file) = day_file_mut(&mut batch.text_files, &day_file) else {
        return Err(unasked());
    };
    let updated =
        write::upsert(&file.updated_target, pin, text).map_err(|refusal| {
            CaptureError::usage_code(
                refusal.message().to_string(),
                format!("gap_note_{}", refusal.as_str()),
            )
        })?;
    let written = written_from(&updated, pin, text);
    file.updated_target = updated;
    Ok(Some(written))
}

/// Follow outcome plus the post-write day span the empty-bullet
/// planner reuses. Notes never change geometry, so later `-g` and
/// bullet staging must not recompute it.
pub(super) struct FollowOutcome {
    pub(super) moves: Vec<FollowMove>,
    pub(super) warnings: Vec<CaptureWarning>,
    pub(super) after_day: Option<DaySpan>,
}

impl FollowOutcome {
    fn empty() -> Self {
        Self {
            moves: Vec::new(),
            warnings: Vec::new(),
            after_day: None,
        }
    }
}

/// Follow Gap Notes covered by this capture's own write.
///
/// Runs before `stage_gap_note` so `-g` and the offer engine see the
/// followed ledger. Only notes attached before the write and covered
/// after it move, on the write basis. The move commits in the same
/// atomic batch. Joins are computed once here and shared with the
/// covered warnings, so the lane gains no extra day-span work beyond
/// what `covered_warnings` already paid.
pub(super) fn apply_follow(
    batch: &mut PlannedCaptureBatch,
    request: &CaptureRequest,
) -> FollowOutcome {
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let Some(file) = day_file_mut(&mut batch.text_files, &day_file) else {
        return FollowOutcome::empty();
    };
    if file.original_target == file.updated_target {
        return FollowOutcome::empty();
    }
    let now = bob_env::current_datetime();
    let date = now.date();
    let now_min = i64::from(now.hour()) * 60 + i64::from(now.minute());
    let threshold =
        offer_threshold().unwrap_or(join::NUMBERING_THRESHOLD_MINUTES);
    let policy = DaySpanPolicy::today(date, now_min, None);
    let before_day = compute(&adapt_contents(&file.original_target), &policy);
    let after_day = compute(&adapt_contents(&file.updated_target), &policy);
    let before_join =
        join::join(&before_day, &notes_from(&file.original_target), threshold);
    let pre_join =
        join::join(&after_day, &notes_from(&file.updated_target), threshold);
    let lines: Vec<&str> = file.updated_target.lines().collect();
    let after_sections = parse_all_sections(&lines);
    let plan = follow::plan_with_joins(
        Some((&before_day, &before_join)),
        &file.updated_target,
        &after_day,
        &pre_join,
        &after_sections,
        FollowScope::Write,
    );
    let warnings = spent_warnings(&plan, &pre_join);
    if !plan.moves.is_empty() {
        file.updated_target = plan.updated.clone();
    }
    FollowOutcome {
        moves: plan.moves,
        warnings,
        after_day: Some(after_day),
    }
}

/// Keep childless empty gap bullets true to the post-write ledger.
///
/// Runs after follow and `-g` on today's staged day file when that
/// file already changed. Dry runs stage too, so the preview matches.
/// A skipped offer leaves the bullet; `-g` on the same pin transforms
/// it into a note, so the planner inserts nothing for that gap.
pub(super) fn stage_empty_bullets(
    batch: &mut PlannedCaptureBatch,
    request: &CaptureRequest,
    after_day: Option<&DaySpan>,
) {
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let Some(file) = day_file_mut(&mut batch.text_files, &day_file) else {
        return;
    };
    if file.original_target == file.updated_target {
        return;
    }
    let Some(settings) = SyncSettings::load() else {
        return;
    };
    let owned;
    let day = match after_day {
        Some(day) => day,
        None => {
            let now = bob_env::current_datetime();
            let now_min = i64::from(now.hour()) * 60 + i64::from(now.minute());
            owned = compute(
                &adapt_contents(&file.updated_target),
                &DaySpanPolicy::today(now.date(), now_min, None),
            );
            &owned
        }
    };
    let planned = sync::plan(&file.updated_target, day, settings);
    if planned.is_noop() {
        return;
    }
    file.updated_target = planned.updated;
}

/// Compute the post-write offer and optional JSON from the followed
/// ledger.
///
/// `moves` and `warnings` come from [`apply_follow`]; this function
/// never recomputes the day span. Dry runs still report covered warnings
/// from the planned postimage and carry moves for the human preview,
/// but the JSON envelope omits `gap_note` on dry runs (stripped in
/// `success_json`) so existing goldens stay byte-identical.
pub(super) fn finish_gap_note(
    batch: &PlannedCaptureBatch,
    request: &CaptureRequest,
    written: Option<GapNoteWrittenJson>,
    mut moves: Vec<FollowMove>,
    warnings: Vec<CaptureWarning>,
) -> (Option<CaptureGapNoteJson>, Vec<CaptureWarning>) {
    let threshold = offer_threshold();
    let mut offer = if threshold.is_some() {
        offer_from_batch(batch, request.bob_dir.as_path())
    } else {
        None
    };
    if written.is_some() {
        offer = None;
        relocate_move_lines(batch, request, &mut moves);
    }
    let moved: Vec<GapNoteMovedJson> = moves
        .into_iter()
        .map(|item| GapNoteMovedJson {
            from: format_colon(item.from),
            at: format_colon(item.to),
            text: item.text,
            line: item.line,
            start: format_colon(item.start),
            end: format_colon(item.end),
            minutes: item.minutes,
            open: item.open,
        })
        .collect();
    if request.dry_run {
        if moved.is_empty() {
            return (None, warnings);
        }
        // Human preview only; `success_json` strips `gap_note` when
        // `dry_run` so the JSON contract stays omitted.
        let json = CaptureGapNoteJson {
            threshold_minutes: threshold
                .unwrap_or(i64::from(config::DEFAULT_NOTE_PROMPT_MINUTES)),
            offer: None,
            written: None,
            moved,
        };
        return (Some(json), warnings);
    }
    let json = match (offer.is_some(), written.is_some(), !moved.is_empty()) {
        (false, false, false) => None,
        _ => Some(CaptureGapNoteJson {
            threshold_minutes: threshold
                .unwrap_or(i64::from(config::DEFAULT_NOTE_PROMPT_MINUTES)),
            offer,
            written,
            moved,
        }),
    };
    (json, warnings)
}

/// Point each move's receipt line at its row in the final staged day
/// file. `-g` stages after the follow step and can insert a row above a
/// moved note, so the follow plan's line may be one row short. Only the
/// Gaps rows are reparsed; the day span is not recomputed.
fn relocate_move_lines(
    batch: &PlannedCaptureBatch,
    request: &CaptureRequest,
    moves: &mut [FollowMove],
) {
    if moves.is_empty() {
        return;
    }
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let Some(file) = day_file_ref(&batch.text_files, &day_file) else {
        return;
    };
    let rows = notes_from(&file.updated_target);
    for movement in moves.iter_mut() {
        let Ok(pin) = u16::try_from(movement.to) else {
            continue;
        };
        if let Some(row) = rows.iter().find(|row| {
            row.kind == GapRowKind::Note && row.minutes == Some(pin)
        }) {
            movement.line = row.line;
        }
    }
}

/// Covered warnings for the spent notes: attached before, still covered
/// after following. Moved notes no longer warn.
fn spent_warnings(
    plan: &follow::FollowPlan,
    pre_join: &Join,
) -> Vec<CaptureWarning> {
    if plan.spent.is_empty() {
        return Vec::new();
    }
    let covered_by_at: std::collections::BTreeMap<i64, &join::CoveredNote> =
        pre_join
            .covered
            .iter()
            .map(|note| (note.at, note))
            .collect();
    let mut warnings = Vec::new();
    for spent in &plan.spent {
        let Some(covered) = covered_by_at.get(&spent.at) else {
            continue;
        };
        let start = format_colon(covered.session_start);
        let end = format_colon(covered.session_end);
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code: "gap_note_covered",
            label: None,
            count: None,
            message: format!(
                "fill {start}–{end} covers gap note \"{}\" (kept, now covered)",
                spent.text
            ),
        }));
    }
    warnings
}

/// First attached note on a whole-gap (or open-tail) picker stretch.
impl PickerNotes {
    pub(crate) fn first_for(
        &self,
        start: i64,
        end: i64,
        tail: bool,
    ) -> Option<&str> {
        if tail && let Some(note) = self.join.live.first() {
            return Some(note.text.as_str());
        }
        self.join
            .notes_for_gap(start, end)
            .first()
            .map(|note| note.text.as_str())
    }
}

/// Join today's notes for the `x=~` picker. `None` when config cannot
/// load, so the picker stays up and skips the suffix.
pub(crate) fn picker_notes(
    contents: &str,
    date: chrono::NaiveDate,
    now: i64,
) -> Option<PickerNotes> {
    let config = config::load_gaps_config(&config::config_path()).ok()?;
    let threshold = config
        .note_prompt
        .minutes()
        .map(i64::from)
        .unwrap_or(join::NUMBERING_THRESHOLD_MINUTES);
    let rows = adapt_contents(contents);
    let notes = notes_from(contents);
    let day = compute(&rows, &DaySpanPolicy::today(date, now, None));
    Some(PickerNotes {
        join: join::join(&day, &notes, threshold),
    })
}

fn offer_from_batch(
    batch: &PlannedCaptureBatch,
    bob_dir: &std::path::Path,
) -> Option<GapNoteOffer> {
    let threshold = offer_threshold()?;
    let touched = gestures_from_items(
        &batch
            .items
            .iter()
            .map(|item| &item.result)
            .collect::<Vec<_>>(),
    );
    if touched.is_empty() {
        return None;
    }
    let day_file = pomodoro::day_file_for(bob_dir);
    let file = day_file_ref(&batch.text_files, &day_file)?;
    let contents = &file.updated_target;
    let now = bob_env::current_datetime();
    let date = now.date();
    let mut now_min = i64::from(now.hour()) * 60 + i64::from(now.minute());
    let rows = adapt_contents(contents);
    // A start may snap a few minutes past wall-clock `now`. The offer
    // engine's map stops at `now`, so evaluate at the session start when
    // that is later; otherwise the back-gap ending at the start is missing.
    for (line, gesture) in &touched {
        if *gesture != Gesture::Started {
            continue;
        }
        if let Some(row) = rows.iter().find(|row| row.line == *line)
            && row.start > now_min
        {
            now_min = row.start;
        }
    }
    offer::offer(
        &rows,
        &notes_from(contents),
        date,
        now_min,
        threshold,
        &touched,
    )
}

fn gestures_from_items(items: &[&CaptureItemResult]) -> Vec<(usize, Gesture)> {
    let mut touched = Vec::new();
    for item in items {
        if let Some(start) = item.pomodoro_start.as_ref() {
            touched.push((start.pomodoro_line, Gesture::Started));
        }
        if let Some(close) = item.pomodoro_close.as_ref() {
            touched.push((close.pomodoro_line, Gesture::Closed));
        }
        if let Some(past) = item.pomodoro_past.as_ref()
            && past.segment.is_none()
        {
            touched.push((past.line, Gesture::TailRecorded));
        }
        if let Some(took) = item.took.as_ref()
            && took.tail_recorded
            && let Some(row) = took.row.as_ref()
        {
            touched.push((row.line, Gesture::TailRecorded));
        }
    }
    touched
}

fn notes_from(contents: &str) -> Vec<GapNoteRow> {
    let lines: Vec<&str> = contents.lines().collect();
    parse_all_sections(&lines)
        .into_iter()
        .flat_map(|section| section.rows)
        .collect()
}

fn offer_threshold() -> Option<i64> {
    // A missing config file is a default prompt. A load/parse failure
    // skips the offer rather than failing capture.
    let prompt = config::load_gaps_config(&config::config_path())
        .ok()?
        .note_prompt;
    match prompt {
        NotePrompt::Minutes(minutes) => Some(i64::from(minutes)),
        NotePrompt::Off => None,
    }
}

fn pin_from_offer(offer: &GapNoteOffer) -> Option<u16> {
    let minutes = interval::parse_hhmm(&offer.pin)?;
    u16::try_from(minutes).ok()
}

fn written_from(contents: &str, pin: u16, text: &str) -> GapNoteWrittenJson {
    let line = notes_from(contents)
        .into_iter()
        .find(|row| row.kind == GapRowKind::Note && row.minutes == Some(pin))
        .map(|row| row.line)
        .unwrap_or(0);
    GapNoteWrittenJson {
        at: format_colon(i64::from(pin)),
        text: text.trim().to_string(),
        line,
    }
}

fn day_file_ref<'a>(
    files: &'a [StagedTextFile],
    day_file: &std::path::Path,
) -> Option<&'a StagedTextFile> {
    files.iter().find(|file| file.target == day_file)
}

fn day_file_mut<'a>(
    files: &'a mut [StagedTextFile],
    day_file: &std::path::Path,
) -> Option<&'a mut StagedTextFile> {
    files.iter_mut().find(|file| file.target == day_file)
}

fn unasked() -> CaptureError {
    CaptureError::usage_code(
        "this capture has no Gap Note offer; drop -g/--gap-note",
        "gap_note_unasked",
    )
}
