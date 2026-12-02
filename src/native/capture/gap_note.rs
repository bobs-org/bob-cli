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
use crate::native::day_span::compute::{compute, DaySpanPolicy};
use crate::native::day_span::interval;
use crate::native::env as bob_env;
use crate::native::gap_notes::join::{self, Join};
use crate::native::gap_notes::offer::{
    self, format_colon, GapNoteOffer, Gesture,
};
use crate::native::gap_notes::parse::{
    parse_all_sections, GapNoteRow, GapRowKind,
};
use crate::native::gap_notes::write;
use crate::native::pomodoro;

/// Additive capture JSON for one Gap Note offer and optional write.
///
/// Omitted from the envelope when both `offer` and `written` are null so
/// existing goldens stay byte-identical. When present, both keys are
/// always serialized (`offer` may be JSON null).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CaptureGapNoteJson {
    pub(crate) threshold_minutes: i64,
    pub(crate) offer: Option<GapNoteOffer>,
    pub(crate) written: Option<GapNoteWrittenJson>,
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

/// Compute the post-write offer, covered warnings, and optional JSON.
///
/// Dry runs still report covered warnings from the planned postimage.
/// The `gap_note` object itself is omitted on dry runs and when both
/// `offer` and `written` are null.
pub(super) fn finish_gap_note(
    batch: &PlannedCaptureBatch,
    request: &CaptureRequest,
    written: Option<GapNoteWrittenJson>,
) -> (Option<CaptureGapNoteJson>, Vec<CaptureWarning>) {
    let warnings = covered_warnings(batch, &request.bob_dir);
    if request.dry_run {
        return (None, warnings);
    }
    let threshold = offer_threshold();
    let mut offer = if threshold.is_some() {
        offer_from_batch(batch, request.bob_dir.as_path())
    } else {
        None
    };
    if written.is_some() {
        offer = None;
    }
    let json = match (offer.is_some(), written.is_some(), threshold) {
        (false, false, _) => None,
        (_, _, threshold) => Some(CaptureGapNoteJson {
            threshold_minutes: threshold
                .unwrap_or(i64::from(config::DEFAULT_NOTE_PROMPT_MINUTES)),
            offer,
            written,
        }),
    };
    (json, warnings)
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
    }
    touched
}

fn covered_warnings(
    batch: &PlannedCaptureBatch,
    bob_dir: &std::path::Path,
) -> Vec<CaptureWarning> {
    let day_file = pomodoro::day_file_for(bob_dir);
    let Some(file) = day_file_ref(&batch.text_files, &day_file) else {
        return Vec::new();
    };
    if file.original_target == file.updated_target {
        return Vec::new();
    }
    let now = bob_env::current_datetime();
    let date = now.date();
    let now_min = i64::from(now.hour()) * 60 + i64::from(now.minute());
    let threshold =
        offer_threshold().unwrap_or(join::NUMBERING_THRESHOLD_MINUTES);
    let before = join_contents(&file.original_target, date, now_min, threshold);
    let after = join_contents(&file.updated_target, date, now_min, threshold);
    let attached_before: std::collections::BTreeSet<i64> = before
        .attached
        .iter()
        .flat_map(|(_, _, notes)| notes.iter().map(|note| note.at))
        .chain(before.live.iter().map(|note| note.at))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut warnings = Vec::new();
    for note in &after.covered {
        if !attached_before.contains(&note.at) || !seen.insert(note.at) {
            continue;
        }
        let start = format_colon(note.session_start);
        let end = format_colon(note.session_end);
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code: "gap_note_covered",
            label: None,
            count: None,
            message: format!(
                "fill {start}–{end} covers gap note \"{}\" (kept, now covered)",
                note.text
            ),
        }));
    }
    warnings
}

fn join_contents(
    contents: &str,
    date: chrono::NaiveDate,
    now: i64,
    threshold: i64,
) -> Join {
    let day = compute(
        &adapt_contents(contents),
        &DaySpanPolicy::today(date, now, None),
    );
    join::join(&day, &notes_from(contents), threshold)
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
