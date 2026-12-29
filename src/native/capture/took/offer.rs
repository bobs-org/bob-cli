//! `past_record` dry-run offer for one whole-item `!note:id` close.
//!
//! Every whole-item `!note:id` dry run carries `past_record`. When the close
//! is ineligible it is `{supported: true, eligible: false, reason}`. When
//! eligible it is the full slot table with per-digit verdicts, answers,
//! teaching copy, gap annotations, ribbon beads, default, and manual draft.
//! Clients select without computing; `bob -T <answer>` is authoritative.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::Serialize;

use super::super::{
    pomodoro_close::SnapshotCloseVault,
    pomodoro_past::{
        overlaps, resolve_clock_member_target, resolve_member_target,
    },
    pomodoro_timeline::{SegmentKind, Timeline},
};
use super::{
    check_eligibility,
    timer::{is_running, minute_of_day, zero_plan},
    TookDay, TookEligibilityInput, TookIdentity, TookMode,
};
use crate::native::{
    config::PlanConfig,
    day_span::adapter::{adapt_contents, RowClock, SpanRow},
    day_span::stretch::{uncovered_stretches, UncoveredStretch},
    gap_notes::offer::OfferBead,
    gap_notes::parse::parse_all_sections,
    note_tasks::{self, BlockIdLookup},
    pomodoro_themes::Catalog,
};

/// Additive per-item `past_record` offer on dry-run `!note:id` items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordJson {
    pub(crate) supported: bool,
    pub(crate) eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) task: Option<PastRecordTaskJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source: Option<PastRecordSourceJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clock: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hue: Option<crate::native::pomodoro_themes::ThemeRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default: Option<PastRecordDefaultJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) slots: Option<Vec<PastRecordSlotJson>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) zero: Option<PastRecordZeroJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ribbon: Option<PastRecordRibbonJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordTaskJson {
    pub(crate) path: String,
    pub(crate) block_id: String,
    pub(crate) title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordSourceJson {
    pub(crate) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    pub(crate) siblings: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordDefaultJson {
    pub(crate) slot: usize,
    pub(crate) n: u32,
    pub(crate) answer: String,
}

/// What answer `0` does, in the words a client shows beside the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordZeroJson {
    pub(crate) disposition: &'static str,
    pub(crate) label: String,
    /// Opaque; pass it back with `--expect-took-zero`.
    pub(crate) guard: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordSlotJson {
    pub(crate) key: String,
    pub(crate) kind: &'static str,
    pub(crate) label: String,
    pub(crate) edge: String,
    pub(crate) rounded: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gap: Option<PastRecordGapJson>,
    pub(crate) options: Vec<PastRecordOptionJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordGapJson {
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) minutes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordOptionJson {
    pub(crate) n: u32,
    pub(crate) minutes: u64,
    pub(crate) verdict: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) answer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) window: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) manual: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) trim: Option<PastRecordTrimJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordTrimJson {
    pub(crate) name: String,
    pub(crate) minutes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PastRecordRibbonJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) before: Option<OfferBead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) after: Option<OfferBead>,
}

pub(crate) struct OfferInput<'a> {
    pub(crate) bob_dir: &'a Path,
    pub(crate) staged: BTreeMap<PathBuf, Option<String>>,
    pub(crate) day_file: &'a Path,
    pub(crate) day_contents: &'a str,
    pub(crate) task_relative: &'a Path,
    pub(crate) task_absolute: &'a Path,
    pub(crate) block_id: &'a str,
    pub(crate) task_contents: &'a str,
    pub(crate) today: NaiveDate,
    pub(crate) now: NaiveDateTime,
    pub(crate) settings: &'a note_tasks::NoteTaskSettings,
    pub(crate) plan: &'a PlanConfig,
    pub(crate) catalog: &'a Catalog,
    pub(crate) recorded_windows: &'a [(i64, i64)],
}

pub(crate) fn ineligible(reason: &str) -> PastRecordJson {
    PastRecordJson {
        supported: true,
        eligible: false,
        reason: Some(reason.to_string()),
        task: None,
        source: None,
        name: None,
        clock: None,
        hue: None,
        as_of: None,
        default: None,
        slots: None,
        zero: None,
        ribbon: None,
    }
}

fn format_hhmm(minutes: i64) -> String {
    let wrapped = minutes.rem_euclid(1440);
    format!("{:02}{:02}", wrapped / 60, wrapped % 60)
}

fn ceil5(minutes: i64) -> i64 {
    ((minutes + 4) / 5) * 5
}

fn display_relative(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Build the dry-run offer. Never fails the capture: any internal problem
/// degrades to an ineligible offer with a stable reason.
pub(crate) fn past_record_for_dry_run(input: OfferInput<'_>) -> PastRecordJson {
    let scan = note_tasks::scan(input.task_contents, input.settings);
    let mode = match scan.by_block_id(input.block_id) {
        BlockIdLookup::Found(task) => {
            if task.status_type == note_tasks::TaskStatusType::Done {
                TookMode::AlreadyDoneToday
            } else {
                TookMode::OpenClose
            }
        }
        _ => return ineligible("not_task"),
    };
    let mut staged = input.staged.clone();
    staged.insert(
        input.day_file.to_path_buf(),
        Some(input.day_contents.to_string()),
    );
    let vault =
        SnapshotCloseVault::from_staged(input.bob_dir.to_path_buf(), staged);
    let eligible = match check_eligibility(
        &vault,
        input.task_absolute,
        TookEligibilityInput {
            identity: TookIdentity {
                path: input.task_relative.to_path_buf(),
                block_id: input.block_id.to_string(),
            },
            task_contents: input.task_contents,
            day: Some(TookDay {
                path: input.day_file,
                contents: input.day_contents,
            }),
            settings: input.settings,
            plan: input.plan,
            catalog: input.catalog,
            today: input.today,
            mode,
        },
    ) {
        Ok(eligible) => eligible,
        Err(reason) => return ineligible(reason.as_str()),
    };

    let task_line = input
        .task_contents
        .lines()
        .nth(eligible.source_line.saturating_sub(1))
        .unwrap_or_default();
    // Same body rule as the `task_complete` receipt: the text after the
    // status box, then the global filter, inline fields, and block ID.
    let task_body = task_line
        .find("] ")
        .map(|index| &task_line[index + 2..])
        .unwrap_or(task_line);
    let title = note_tasks::clean_description(
        task_body,
        &input.settings.global_filter,
        Some(input.block_id),
    );
    let row_name = eligible
        .effective_type
        .clone()
        .or_else(|| eligible.name.clone())
        .unwrap_or_default();
    let clock = if eligible.clock.off_clock {
        "off"
    } else {
        "on"
    };
    let hue = hue_for_offer(
        input.catalog,
        eligible.effective_type_key.as_deref(),
        eligible.effective_type.as_deref(),
        eligible.name.as_deref(),
    );
    let as_of = format!("{:02}{:02}", input.now.hour(), input.now.minute());
    let (slots, default_answer) = build_slots(
        input.day_contents,
        input.today,
        input.now,
        input.recorded_windows,
        &row_name,
    );
    let ribbon = build_ribbon(input.day_contents, &slots);
    let zero = zero_plan(
        &super::vault_relative(input.bob_dir, input.day_file),
        input.day_contents,
        input.now,
    );
    PastRecordJson {
        supported: true,
        eligible: true,
        reason: None,
        task: Some(PastRecordTaskJson {
            path: display_relative(input.task_relative),
            block_id: input.block_id.to_string(),
            title,
        }),
        source: Some(PastRecordSourceJson {
            line: eligible.ledger_line,
            name: eligible.name.clone(),
            siblings: eligible.sibling_link_count,
        }),
        name: Some(row_name),
        clock: Some(clock.to_string()),
        hue,
        as_of: Some(as_of),
        default: Some(PastRecordDefaultJson {
            slot: 0,
            n: 1,
            answer: default_answer,
        }),
        slots: Some(slots),
        zero: Some(PastRecordZeroJson {
            disposition: zero.disposition(),
            label: zero.label,
            guard: zero.guard,
        }),
        ribbon: Some(ribbon),
    }
}

fn hue_for_offer(
    catalog: &Catalog,
    key: Option<&str>,
    display: Option<&str>,
    placeholder: Option<&str>,
) -> Option<crate::native::pomodoro_themes::ThemeRef> {
    if let (Some(key), Some(display)) = (key, display) {
        return Some(catalog.theme_ref(key, display));
    }
    if let Some(name) = placeholder {
        let mut refs = catalog.theme_refs_for_name(name);
        if let Some(first) = refs.pop() {
            return Some(first);
        }
    }
    None
}

struct SlotSeed {
    key: String,
    kind: &'static str,
    label: String,
    edge: String,
    rounded: i64,
    gap: Option<PastRecordGapJson>,
    raw_for: Box<dyn Fn(u32) -> String>,
}

/// Build the slot table and the default answer for its first slot.
fn build_slots(
    day_contents: &str,
    today: NaiveDate,
    now: NaiveDateTime,
    recorded: &[(i64, i64)],
    row_name: &str,
) -> (Vec<PastRecordSlotJson>, String) {
    let now_min = minute_of_day(now);
    let ceil_now = ceil5(now_min);
    let edge_now = if ceil_now == 1440 {
        "0000".to_string()
    } else {
        format_hhmm(ceil_now)
    };
    let rows = adapt_contents(day_contents);
    let map = uncovered_stretches(&rows, now_min);
    let notes = gap_notes_for_day(day_contents);
    let running: Vec<&SpanRow> =
        rows.iter().filter(|row| is_running(row, now_min)).collect();
    let mut seeds: Vec<SlotSeed> = Vec::new();
    // Time that a running timer already claims is never offered as "now".
    let now_is_claimed = running
        .iter()
        .any(|row| overlaps(ceil_now - 5, ceil_now, row.start, row.end));
    if !now_is_claimed {
        seeds.push(SlotSeed {
            key: "now".to_string(),
            kind: "now",
            label: "ending now".to_string(),
            edge: edge_now,
            rounded: (ceil_now - now_min).max(0),
            gap: None,
            raw_for: Box::new(|n| n.to_string()),
        });
    }
    // The gap that the slot before the timer already covers in full.
    let mut covered_gap: Option<(i64, i64)> = None;
    if let Some(first) = running.iter().min_by_key(|row| (row.start, row.line))
    {
        let seed = before_running_seed(
            first,
            &map.stretches,
            &notes,
            day_contents,
            now_min,
        );
        covered_gap = map
            .stretches
            .iter()
            .find(|s| s.end == first.start && s.end - s.start == 5)
            .map(|s| (s.start, s.end));
        seeds.push(seed);
    }
    // Tail gap after the last session, when it differs from ending now.
    if map.has_timed
        && let Some(tail) = map
            .stretches
            .iter()
            .find(|s| s.end == now_min.clamp(0, 1440))
        && tail.end > tail.start
    {
        let edge = format_hhmm(tail.start);
        let label = last_session_label(&rows, tail.start);
        seeds.push(SlotSeed {
            key: "after_last".to_string(),
            kind: "after_last",
            label,
            edge,
            rounded: 0,
            gap: None,
            raw_for: Box::new(|n| format!("{n}~")),
        });
    }
    // Open middle gaps, newest first. Head (start 0) and tail (end now)
    // never become gap slots.
    let now_clamped = now_min.clamp(0, 1440);
    let mut middles: Vec<(i64, i64)> = map
        .stretches
        .iter()
        .filter(|s| s.start > 0 && s.end < now_clamped)
        .map(|s| (s.start, s.end))
        .filter(|span| covered_gap != Some(*span))
        .collect();
    middles.sort_by(|a, b| b.0.cmp(&a.0));
    for (start, end) in middles {
        if seeds.len() >= 6 {
            break;
        }
        let hhmm = format_hhmm(start);
        let gap = gap_json(start, end, &notes);
        let label = match &gap.note {
            Some(text) => {
                let excerpt = excerpt_text(text, 24);
                format!("gap {hhmm} {excerpt}")
            }
            None => format!("gap {hhmm}"),
        };
        seeds.push(SlotSeed {
            key: format!("gap-{hhmm}"),
            kind: "gap",
            label,
            edge: hhmm.clone(),
            rounded: 0,
            gap: Some(gap),
            raw_for: Box::new(move |n| format!("{n}~{hhmm}")),
        });
    }
    seeds.truncate(6);
    let first_plain = seeds
        .first()
        .map(|seed| (seed.raw_for)(1))
        .unwrap_or_else(|| "1".to_string());
    let has_open_timer = rows.iter().any(|row| row.open && !row.malformed);
    let slots: Vec<PastRecordSlotJson> = seeds
        .into_iter()
        .map(|seed| {
            let options = (1_u32..=9_u32)
                .map(|n| {
                    build_option(
                        n,
                        &seed,
                        day_contents,
                        today,
                        now,
                        recorded,
                        row_name,
                        has_open_timer,
                    )
                })
                .collect();
            PastRecordSlotJson {
                key: seed.key,
                kind: seed.kind,
                label: seed.label,
                edge: seed.edge,
                rounded: seed.rounded,
                gap: seed.gap,
                options,
            }
        })
        .collect();
    // A refused default still names the attempt: clients need a nonempty
    // answer to call the offer usable, and Enter follows the verdict.
    let default_answer = slots
        .first()
        .filter(|_| !running.is_empty())
        .and_then(|slot| slot.options.first())
        .and_then(|option| option.answer.clone())
        .unwrap_or(first_plain);
    (slots, default_answer)
}

/// The slot that ends where the earliest running timer starts.
///
/// A clock pin fills free time that touches the start. With none, the end of
/// the newest closed Pomodoro is the same minute, and `!` can trim it. When
/// neither fits, the clock pin stays so the planner explains its refusal.
fn before_running_seed(
    first: &SpanRow,
    stretches: &[UncoveredStretch],
    notes: &[(i64, String)],
    day_contents: &str,
    now_min: i64,
) -> SlotSeed {
    let hhmm = format_hhmm(first.start);
    let label = match first.name.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(name) => format!("before {name} {hhmm}"),
        None => format!("before {hhmm}"),
    };
    let gap = stretches
        .iter()
        .find(|s| s.end == first.start)
        .map(|s| gap_json(s.start, s.end, notes));
    let back_to_back = gap.is_none()
        && Timeline::build(day_contents, now_min, ceil5(now_min))
            .numbered
            .first()
            .is_some_and(|segment| {
                segment.kind == SegmentKind::Pomodoro
                    && segment.end == first.start
            });
    let edge = hhmm.clone();
    SlotSeed {
        key: "before_running".to_string(),
        kind: "before_running",
        label,
        edge,
        rounded: 0,
        gap,
        raw_for: if back_to_back {
            Box::new(|n| format!("{n}~1+"))
        } else {
            Box::new(move |n| format!("{n}~{hhmm}+"))
        },
    }
}

fn gap_json(
    start: i64,
    end: i64,
    notes: &[(i64, String)],
) -> PastRecordGapJson {
    PastRecordGapJson {
        start: format_hhmm(start),
        end: format_hhmm(end),
        minutes: (end - start).max(0),
        note: notes
            .iter()
            .find(|(pin, _)| *pin >= start && *pin < end)
            .map(|(_, text)| text.clone()),
    }
}

fn last_session_label(
    rows: &[crate::native::day_span::adapter::SpanRow],
    tail_start: i64,
) -> String {
    let mut best: Option<&crate::native::day_span::adapter::SpanRow> = None;
    for row in rows {
        if row.canceled || row.malformed || row.start == row.end {
            continue;
        }
        if row.end <= tail_start
            && best.is_none_or(|current| row.end >= current.end)
        {
            best = Some(row);
        }
    }
    match best {
        Some(row) => match &row.name {
            Some(name) => format!("after {} {}", name, format_hhmm(tail_start)),
            None => format!("after {}", format_hhmm(tail_start)),
        },
        None => format!("after {}", format_hhmm(tail_start)),
    }
}

fn gap_notes_for_day(day_contents: &str) -> Vec<(i64, String)> {
    let lines: Vec<&str> = day_contents.lines().collect();
    let mut out = Vec::new();
    for section in parse_all_sections(&lines) {
        for row in section.rows {
            if row.kind != crate::native::gap_notes::parse::GapRowKind::Note {
                continue;
            }
            if let (Some(pin), Some(text)) = (row.minutes, row.text) {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    out.push((i64::from(pin), text));
                }
            }
        }
    }
    out
}

fn excerpt_text(text: &str, max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    flat.chars().take(max_chars).collect::<String>() + "\u{2026}"
}

fn build_option(
    n: u32,
    seed: &SlotSeed,
    day_contents: &str,
    today: NaiveDate,
    now: NaiveDateTime,
    recorded: &[(i64, i64)],
    row_name: &str,
    has_open_timer: bool,
) -> PastRecordOptionJson {
    let manual = |raw: &str| {
        let draft = manual_for(row_name, raw);
        (!has_open_timer || manual_resolves(&draft, day_contents))
            .then_some(draft)
    };
    // Each candidate is parsed and planned exactly once; the two errors
    // are kept so the refuse path teaches with the trim attempt first.
    let plain_raw = (seed.raw_for)(n);
    let plain = parse_spec(&plain_raw)
        .map(|spec| plan_one(&spec, day_contents, today, now, recorded));
    if let Some(Ok(placed)) = plain.as_ref()
        && placed.trims.is_empty()
    {
        return ok_option(n, &plain_raw, placed, manual(&plain_raw));
    }
    let trim_raw = format!("{plain_raw}!");
    let trim = parse_spec(&trim_raw)
        .map(|spec| plan_one(&spec, day_contents, today, now, recorded));
    if let Some(Ok(placed)) = trim.as_ref()
        && !placed.trims.is_empty()
    {
        let first = &placed.trims[0];
        let answer = trim_raw.clone();
        return PastRecordOptionJson {
            n,
            minutes: placed.window.minutes,
            verdict: "trim",
            answer: Some(answer.clone()),
            window: Some(placed.window.range_text.clone()),
            manual: manual(&answer),
            trim: Some(PastRecordTrimJson {
                name: first.name.clone(),
                minutes: first.taken,
            }),
            code: None,
            message: Some(format!(
                "takes {}m from {} \u{b7} press {n} again to trim",
                first.taken, first.name
            )),
        };
    }
    // Both failed: refuse with the trim attempt's teaching when it exists,
    // else the plain attempt's. The code is the planner's own code when it
    // has one (mirroring `-T`); most window refusals carry no code, in
    // which case only the failure itself is the contract.
    let err = trim
        .and_then(Result::err)
        .or_else(|| plain.and_then(Result::err));
    let (code, message) = match err {
        Some((code, message)) => (code, first_line(&message)),
        None => (None, format!("No free {}m slot", u64::from(n) * 5)),
    };
    PastRecordOptionJson {
        n,
        minutes: u64::from(n) * 5,
        verdict: "refuse",
        answer: None,
        window: None,
        manual: None,
        trim: None,
        code,
        message: Some(message),
    }
}

fn ok_option(
    n: u32,
    raw: &str,
    placed: &super::super::pomodoro_past::MemberPlacement,
    manual: Option<String>,
) -> PastRecordOptionJson {
    PastRecordOptionJson {
        n,
        minutes: placed.window.minutes,
        verdict: "ok",
        answer: Some(raw.to_string()),
        window: Some(placed.window.range_text.clone()),
        manual,
        trim: None,
        code: None,
        message: None,
    }
}

fn manual_for(row_name: &str, answer: &str) -> String {
    let lower = row_name.to_lowercase();
    let slug: String = lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if slug.is_empty() {
        format!("x={answer}")
    } else {
        format!("x={slug}{answer}")
    }
}

/// True when `x=` accepts the draft's target. An open timed namesake refuses
/// an unplaced or numbered `x=NAME`, though `-T` records the same time.
fn manual_resolves(draft: &str, day_contents: &str) -> bool {
    let answer = draft.strip_prefix("x=").unwrap_or(draft);
    let Some(spec) = parse_spec(answer) else {
        return false;
    };
    let clock_pinned = spec
        .segment
        .as_ref()
        .is_some_and(|segment| segment.is_clock());
    if clock_pinned {
        resolve_clock_member_target(day_contents, &spec).is_ok()
    } else {
        resolve_member_target(day_contents, &spec, "").is_ok()
    }
}

fn parse_spec(
    raw: &str,
) -> Option<crate::native::capture_language::PomodoroPastSpec> {
    match super::super::cli::parse_took_answer(raw) {
        Ok(super::TookAnswer::Past(spec)) => Some(spec),
        _ => None,
    }
}

/// Plan one candidate answer, keeping the planner's own error (code and
/// message) so the refuse path mirrors `-T` exactly.
fn plan_one(
    spec: &crate::native::capture_language::PomodoroPastSpec,
    day_contents: &str,
    today: NaiveDate,
    now: NaiveDateTime,
    recorded: &[(i64, i64)],
) -> Result<
    super::super::pomodoro_past::MemberPlacement,
    (Option<String>, String),
> {
    super::super::pomodoro_past::plan_member(
        spec,
        day_contents,
        today,
        now,
        recorded,
    )
    .map_err(|error| (error.code().map(str::to_string), error.message.clone()))
}

fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or(message).to_string()
}

fn build_ribbon(
    day_contents: &str,
    slots: &[PastRecordSlotJson],
) -> PastRecordRibbonJson {
    let Some(first) = slots.first() else {
        return PastRecordRibbonJson {
            before: None,
            after: None,
        };
    };
    let window = first
        .options
        .iter()
        .find(|o| o.verdict != "refuse")
        .and_then(|o| o.window.as_deref())
        .and_then(parse_window);
    let (wstart, wend) = window.unwrap_or_else(|| {
        // Theoretical 5m ending at the slot edge.
        let end = parse_hhmm(&first.edge).unwrap_or(0);
        ((end - 5).rem_euclid(1440), end)
    });
    let rows = adapt_contents(day_contents);
    let mut before: Option<OfferBead> = None;
    let mut after: Option<OfferBead> = None;
    for row in &rows {
        if row.canceled || row.malformed || row.start == row.end {
            continue;
        }
        if row.end <= wstart && before.as_ref().is_none_or(|_| true) {
            let better = match &before {
                Some(_) if bead_end(&before) >= row.end => false,
                _ => true,
            };
            if better {
                before = Some(bead_for(row));
            }
        }
        if row.start >= wend && after.is_none() {
            after = Some(bead_for(row));
        }
    }
    // Keep the nearest only: recompute by distance.
    let mut best_before: Option<OfferBead> = None;
    let mut best_after: Option<OfferBead> = None;
    for row in &rows {
        if row.canceled || row.malformed || row.start == row.end {
            continue;
        }
        if row.end <= wstart {
            let replace = match &best_before {
                None => true,
                Some(current) => {
                    row.end > parse_hhmm(&current.end).unwrap_or(-1)
                }
            };
            if replace {
                best_before = Some(bead_for(row));
            }
        }
        if row.start >= wend {
            let replace = match &best_after {
                None => true,
                Some(current) => {
                    row.start < parse_hhmm(&current.start).unwrap_or(9999)
                }
            };
            if replace {
                best_after = Some(bead_for(row));
            }
        }
    }
    let _ = before;
    PastRecordRibbonJson {
        before: best_before,
        after: best_after,
    }
}

fn bead_end(bead: &Option<OfferBead>) -> i64 {
    bead.as_ref().and_then(|b| parse_hhmm(&b.end)).unwrap_or(-1)
}

fn bead_for(row: &crate::native::day_span::adapter::SpanRow) -> OfferBead {
    OfferBead {
        name: row.name.clone(),
        start: format_hhmm(row.start),
        end: format_hhmm(row.end),
        clock: match row.clock {
            RowClock::Worked => "on",
            RowClock::OffClock => "off",
        },
        hue: row.hue.clone(),
        running: row.open,
    }
}

fn parse_window(window: &str) -> Option<(i64, i64)> {
    let (start, end) = window.split_once('-')?;
    Some((parse_hhmm(start)?, parse_hhmm(end)?))
}

fn parse_hhmm(hhmm: &str) -> Option<i64> {
    if hhmm.len() != 4 {
        return None;
    }
    let value: i64 = hhmm.parse().ok()?;
    Some((value / 100) * 60 + (value % 100))
}
