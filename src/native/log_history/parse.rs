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
    /// The date of a legacy Schedule entry, which records when the task moves
    /// rather than when the entry was written. It can lie in the future, so
    /// [`LogUse::as_of`] caps it at Bob's day after the facts load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transition_date: Option<NaiveDate>,
}

impl LogUse {
    /// This use as Bob's day `today` sees it.
    pub(crate) fn as_of(mut self, today: NaiveDate) -> Self {
        if self.transition_date.is_some_and(|date| date > today) {
            self.last_used = format_date(today);
            self.sort_key = midnight(&self.last_used);
        }
        self
    }
}

/// Facts read from one note alone. They name no current day, so the shared
/// vault cache can keep them until the note changes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct NoteScan {
    pub(crate) uses: Vec<LogUse>,
    pub(crate) excluded: BTreeMap<LogKind, Excluded>,
}

impl NoteScan {
    pub(crate) fn is_empty(&self) -> bool {
        self.uses.is_empty() && self.excluded.is_empty()
    }
}

pub(crate) fn scan_note(
    contents: &str,
    daily_date: Option<NaiveDate>,
) -> NoteScan {
    scan_note_counted(contents, daily_date).0
}

/// [`scan_note`] plus how many parent lookups it made, for the scaling guard.
pub(super) fn scan_note_counted(
    contents: &str,
    daily_date: Option<NaiveDate>,
) -> (NoteScan, usize) {
    let spans = capture::line_spans(contents);
    let lines = spans.iter().map(|line| line.text).collect::<Vec<_>>();
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let mut scan = NoteScan::default();
    let mut parent_lookups = 0;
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
        let marker_indent =
            capture::leading_spaces_or_tabs_len(spans[marker_index].text);
        for child_index in marker_index + 1..spans.len() {
            let child = spans[child_index].text;
            let Some(body) = capture::list_item_body(child) else {
                continue;
            };
            // A list item no deeper than the marker is a nearer parent for
            // every later line, so the marker has no more direct children.
            if capture::leading_spaces_or_tabs_len(child) <= marker_indent {
                break;
            }
            if fenced.contains(&child_index) {
                continue;
            }
            parent_lookups += 1;
            if capture::nearest_shallower_list_item_parent(&spans, child_index)
                != Some(marker_index)
            {
                continue;
            }
            match parse_entry(kind, body) {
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
    (scan, parent_lookups)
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
                transition_date: None,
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
    let EntryTime {
        stamp,
        last_used,
        sort_key,
        transition_date,
    } = parse_stamp(kind, stamp_text).ok_or(EntryReject::Unparsed)?;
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
        transition_date,
    }))
}

struct EntryTime {
    stamp: String,
    last_used: String,
    sort_key: String,
    transition_date: Option<NaiveDate>,
}

fn parse_stamp(kind: LogKind, stamp: &str) -> Option<EntryTime> {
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
                None => midnight(&date_text),
            };
            Some(EntryTime {
                stamp: last_used.clone(),
                last_used,
                sort_key,
                transition_date: None,
            })
        }
        LogKind::Schedule => {
            let lead = split_schedule_log_lead(stamp)?;
            if let Some(stamped) = lead.stamp {
                let (date, time) = parse_task_log_stamp(stamped)?;
                let time = time?;
                let value =
                    format!("{} {}", format_date(date), time.format("%H:%M"));
                Some(EntryTime {
                    stamp: value.clone(),
                    last_used: value.clone(),
                    sort_key: value,
                    transition_date: None,
                })
            } else {
                let first = lead.from.or(lead.to)?;
                let first = parse_date(first)?;
                let date = match lead.from.zip(lead.to) {
                    Some((_, to)) => first.min(parse_date(to)?),
                    None => first,
                };
                let value = format_date(date);
                Some(EntryTime {
                    stamp: stamp.to_string(),
                    sort_key: midnight(&value),
                    last_used: value,
                    transition_date: Some(date),
                })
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

fn midnight(date: &str) -> String {
    format!("{date} 00:00")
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
