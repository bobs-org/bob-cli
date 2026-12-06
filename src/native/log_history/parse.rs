use std::{collections::BTreeMap, sync::OnceLock};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::native::{
    capture::{self, ManagedTaskLogKind},
    gap_notes::parse as gap_parse,
    markdown,
    task_dependencies::blocks::is_cancel_log,
    task_log_stamp::{parse_task_log_stamp, split_schedule_log_lead},
};

use super::{classify, rank, Excluded, LogKind};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LogUse {
    pub(crate) kind: LogKind,
    pub(crate) stamp: String,
    pub(crate) text: String,
    pub(crate) key: String,
    pub(crate) last_used: String,
    /// Lexically sortable at the precision of this log kind.
    pub(crate) sort_key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct NoteScan {
    pub(crate) uses: Vec<LogUse>,
    pub(crate) excluded: BTreeMap<LogKind, Excluded>,
    pub(crate) warnings: Vec<String>,
}

pub(crate) fn scan_note(
    contents: &str,
    today: NaiveDate,
    daily_date: Option<NaiveDate>,
) -> NoteScan {
    let spans = capture::line_spans(contents);
    let lines = spans.iter().map(|line| line.text).collect::<Vec<_>>();
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let mut scan = NoteScan::default();
    if let Some(date) = daily_date {
        scan_gap_rows(&mut scan, contents, date);
    }
    for marker_index in 0..spans.len() {
        if fenced.contains(&marker_index) {
            continue;
        }
        let Some(kind) = marker_kind(spans[marker_index].text) else {
            continue;
        };
        for child_index in marker_index + 1..spans.len() {
            if capture::nearest_shallower_list_item_parent(&spans, child_index)
                != Some(marker_index)
            {
                continue;
            }
            if fenced.contains(&child_index) {
                continue;
            }
            let Some(body) = capture::list_item_body(spans[child_index].text)
            else {
                continue;
            };
            match parse_entry(kind, body, today) {
                Ok(Some(entry)) => scan.uses.push(entry),
                Ok(None) => {}
                Err(EntryReject::Machine) => {
                    excluded_mut(&mut scan.excluded, kind).machine += 1
                }
                Err(EntryReject::Blank) => {
                    excluded_mut(&mut scan.excluded, kind).blank += 1
                }
                Err(EntryReject::TooLong) => {
                    excluded_mut(&mut scan.excluded, kind).too_long += 1
                }
                Err(EntryReject::Unparsed) => {
                    excluded_mut(&mut scan.excluded, kind).unparsed += 1
                }
            }
        }
    }
    if !scan.warnings.is_empty() {
        scan.warnings.truncate(8);
    }
    scan
}

/// Scan the `## Gaps` rows of one canonical daily note dated `date`.
///
/// Only the first-line text of note rows feeds the `gap` catalog; child
/// bullets are detail and never scan, and every real `## Gaps` section reads
/// (writers touch only the first). `last_used` is the note's date plus the
/// row's pin at minute precision. Normalization, the 200-character cap, and
/// `(kind, stamp, key)` deduplication match the other kinds; machine-text
/// filtering does not apply to authored gap prose.
fn scan_gap_rows(scan: &mut NoteScan, contents: &str, date: NaiveDate) {
    let lines: Vec<&str> = contents.lines().collect();
    for section in gap_parse::parse_all_sections(&lines) {
        for row in &section.rows {
            if row.kind == gap_parse::GapRowKind::Empty {
                // Bob-owned scaffolding carries no authored phrase, so it
                // never feeds the catalog and never counts as unparsed.
                continue;
            }
            if row.kind != gap_parse::GapRowKind::Note {
                excluded_mut(&mut scan.excluded, LogKind::Gap).unparsed += 1;
                continue;
            }
            let Some(text) = row.text.as_deref() else {
                excluded_mut(&mut scan.excluded, LogKind::Gap).unparsed += 1;
                continue;
            };
            let body = collapse_whitespace(text);
            if body.is_empty() {
                excluded_mut(&mut scan.excluded, LogKind::Gap).blank += 1;
                continue;
            }
            if row.too_long || body.chars().count() > gap_parse::MAX_NOTE_CHARS
            {
                excluded_mut(&mut scan.excluded, LogKind::Gap).too_long += 1;
                continue;
            }
            let key = rank::normalize(&body);
            if key.is_empty() {
                excluded_mut(&mut scan.excluded, LogKind::Gap).blank += 1;
                continue;
            }
            let minutes = row.minutes.unwrap_or(0);
            let stamp = format!(
                "{} {:02}:{:02}",
                date.format("%Y-%m-%d"),
                minutes / 60,
                minutes % 60
            );
            scan.uses.push(LogUse {
                kind: LogKind::Gap,
                stamp: stamp.clone(),
                text: body,
                key,
                last_used: stamp.clone(),
                sort_key: stamp,
            });
        }
    }
}

fn marker_kind(line: &str) -> Option<LogKind> {
    if is_cancel_log(line) {
        return Some(LogKind::Cancel);
    }
    match capture::parse_managed_task_log_marker(line)? {
        ManagedTaskLogKind::Schedule => Some(LogKind::Schedule),
        ManagedTaskLogKind::Work => Some(LogKind::Work),
        ManagedTaskLogKind::Rotten => Some(LogKind::Rotten),
        ManagedTaskLogKind::Reopen => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryReject {
    Machine,
    Blank,
    TooLong,
    Unparsed,
}

fn parse_entry(
    kind: LogKind,
    entry: &str,
    today: NaiveDate,
) -> Result<Option<LogUse>, EntryReject> {
    let Some((stamp_text, raw_body)) = entry
        .strip_prefix('*')
        .and_then(|rest| rest.split_once("* — "))
    else {
        return Err(EntryReject::Unparsed);
    };
    if stamp_text.contains('*') {
        return Err(EntryReject::Unparsed);
    }
    let body = collapse_whitespace(match kind {
        LogKind::Rotten => strip_rotten_writer_tail(raw_body),
        _ => raw_body,
    });
    if classify::is_machine_text(&body) {
        return Err(EntryReject::Machine);
    }
    if body.is_empty() {
        return Err(EntryReject::Blank);
    }
    if body.chars().count() > 200 {
        return Err(EntryReject::TooLong);
    }
    let (stamp, last_used, sort_key) =
        parse_stamp(kind, stamp_text, today).ok_or(EntryReject::Unparsed)?;
    let key = rank::normalize(&body);
    if key.is_empty() {
        return Err(EntryReject::Blank);
    }
    Ok(Some(LogUse {
        kind,
        stamp,
        text: body,
        key,
        last_used,
        sort_key,
    }))
}

fn parse_stamp(
    kind: LogKind,
    stamp: &str,
    today: NaiveDate,
) -> Option<(String, String, String)> {
    match kind {
        // Gap rows carry no `*STAMP* —` lead; their stamp is the note's date
        // plus the pin, built by `scan_gap_rows`, so this path never runs.
        LogKind::Gap => None,
        LogKind::Work | LogKind::Rotten | LogKind::Cancel => {
            let (date, time) = parse_task_log_stamp(stamp)?;
            let date_text = format_date(date);
            let last_used = match time {
                Some(time) => format!("{date_text} {}", time.format("%H:%M")),
                None => date_text.clone(),
            };
            let sort_key = match time {
                Some(_) => last_used.clone(),
                None => format!("{date_text} 00:00"),
            };
            Some((last_used.clone(), last_used, sort_key))
        }
        LogKind::Schedule => {
            let lead = split_schedule_log_lead(stamp)?;
            if let Some(stamped) = lead.stamp {
                let (date, time) = parse_task_log_stamp(stamped)?;
                let time = time?;
                let value =
                    format!("{} {}", format_date(date), time.format("%H:%M"));
                Some((value.clone(), value.clone(), value))
            } else {
                let first = lead.from.or(lead.to)?;
                let first = parse_date(first)?;
                let date = match lead.from.zip(lead.to) {
                    Some((_, to)) => first.min(parse_date(to)?),
                    None => first,
                }
                .min(today);
                let value = format_date(date);
                Some((
                    stamp.to_string(),
                    value.clone(),
                    format!("{value} 00:00"),
                ))
            }
        }
    }
}

fn parse_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

fn format_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn excluded_mut(
    map: &mut BTreeMap<LogKind, Excluded>,
    kind: LogKind,
) -> &mut Excluded {
    map.entry(kind).or_default()
}

/// Remove only the anchored writer suffixes used by the Rotten log formatters.
pub(crate) fn strip_rotten_writer_tail(body: &str) -> &str {
    static PATTERNS: OnceLock<[regex::Regex; 4]> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            regex::Regex::new(r" · kept \d+×(?: in| at) [^ ·]+$")
                .expect("valid pattern"),
            regex::Regex::new(r" · kept \d+×$").expect("valid pattern"),
            regex::Regex::new(r" · kept in Next$").expect("valid pattern"),
            regex::Regex::new(r" · stayed (?:in|at) .+ after \d+ keeps?$")
                .expect("valid pattern"),
        ]
    });
    for pattern in patterns {
        if let Some(found) = pattern.find(body)
            && found.end() == body.len()
        {
            return body[..found.start()].trim_end();
        }
    }
    body
}
