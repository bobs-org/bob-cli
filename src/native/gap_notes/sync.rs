//! Pure empty-gap-bullet planner: insert, prune, and re-pin.
//!
//! Contract: `docs/gap-notes.md` § Empty gap bullets. `plan` is
//! idempotent, creates no daily note, never touches Note rows, malformed
//! rows, Empty rows with children, or later duplicate sections, and
//! preserves CRLF/LF plus the original final-newline state.

use std::collections::{BTreeMap, BTreeSet};

use super::join::{self, EmptyBullet, StaleEmpty};
use super::parse::{self, GapRowKind};
use super::write::{self, NoteBuf};
use crate::native::config::NotePrompt;
use crate::native::day_span::compute::{DaySpan, Segment};

/// Planner knobs: the opt-out and the offer floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SyncSettings {
    pub(crate) track_empty: bool,
    pub(crate) note_prompt: NotePrompt,
}

impl SyncSettings {
    /// Default: track empty bullets at the 15-minute offer floor.
    #[cfg(test)]
    pub(crate) fn default_tracking() -> Self {
        Self {
            track_empty: true,
            note_prompt: NotePrompt::default(),
        }
    }

    /// Load from the process config. Missing files use the defaults;
    /// a parse or read failure returns `None` so a hook can skip
    /// rather than fail the parent command.
    pub(crate) fn load() -> Option<Self> {
        let gaps = crate::native::config::load_gaps_config(
            &crate::native::config::config_path(),
        )
        .ok()?;
        Some(Self {
            track_empty: gaps.track_empty,
            note_prompt: gaps.note_prompt,
        })
    }

    /// Hooks and `bob gaps sync` insert only when tracking is on.
    pub(crate) fn tracking(self) -> bool {
        self.track_empty && self.note_prompt.minutes().is_some()
    }

    /// Join / short-gap floor. `off` falls back to the five-minute
    /// numbering rule, matching read-side classification.
    pub(crate) fn threshold(self) -> i64 {
        super::threshold_minutes(self.note_prompt)
    }
}

/// One inserted needs-note bullet, with its gap's geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyncAdded {
    pub(crate) at: i64,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
}

/// One pruned childless empty bullet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyncPruned {
    pub(crate) at: i64,
    pub(crate) reason: &'static str,
}

/// Pure sync result: the postimage plus every insert and prune.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyncPlan {
    pub(crate) updated: String,
    pub(crate) added: Vec<SyncAdded>,
    pub(crate) pruned: Vec<SyncPruned>,
}

impl SyncPlan {
    pub(crate) fn is_noop(&self) -> bool {
        self.added.is_empty() && self.pruned.is_empty()
    }
}

/// Insert missing desired pins as `- **HHMM**`, prune childless Empty
/// rows whose pin is not desired (or is a duplicate of a keeper), and
/// drop an emptied heading. `plan(plan(x).updated)` is a no-op.
pub(crate) fn plan(
    contents: &str,
    day: &DaySpan,
    settings: SyncSettings,
) -> SyncPlan {
    let lines: Vec<&str> = contents.lines().collect();
    let sections = parse::parse_all_sections(&lines);
    let all_rows: Vec<_> = sections
        .iter()
        .flat_map(|section| section.rows.iter().cloned())
        .collect();
    let threshold = settings.threshold();
    let (empty, stale) = join::classify_empty(day, &all_rows, threshold);
    let desired = desired_pins(day, &all_rows, settings);
    let tracking = settings.tracking();

    let mut buf = NoteBuf::from(contents);
    let mut pruned = Vec::new();
    if let Some(section) = parse::parse_section(&lines) {
        let mut keepers = BTreeSet::new();
        let mut drains = Vec::new();
        for row in &section.rows {
            if row.kind != GapRowKind::Empty {
                continue;
            }
            if row.children_end > row.line_index + 1 {
                continue;
            }
            let Some(pin) = row.minutes else {
                continue;
            };
            let pin_i = i64::from(pin);
            if desired.contains_key(&pin_i) && keepers.insert(pin) {
                continue;
            }
            drains.push((
                row.line_index,
                row.children_end,
                pin_i,
                prune_reason(row.line, tracking, &empty, &stale),
            ));
        }
        drains.sort_by_key(|(start, _, _, _)| std::cmp::Reverse(*start));
        for (start, end, at, reason) in drains {
            let end = end.min(buf.lines.len());
            if start < end {
                buf.lines.drain(start..end);
            }
            pruned.push(SyncPruned { at, reason });
        }
        pruned.reverse();
    }

    let mut added = Vec::new();
    let refs: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    if parse::parse_section(&refs).is_none() {
        let pins: Vec<u16> =
            desired.keys().copied().filter_map(pin_u16).collect();
        if !pins.is_empty() {
            buf.append_empty_rows(&pins);
            for (at, (start, end, minutes)) in &desired {
                added.push(SyncAdded {
                    at: *at,
                    start: *start,
                    end: *end,
                    minutes: *minutes,
                });
            }
        }
    } else {
        for (at, (start, end, minutes)) in &desired {
            let Some(pin) = pin_u16(*at) else {
                continue;
            };
            let parsed: Vec<&str> =
                buf.lines.iter().map(String::as_str).collect();
            let Some(section) = parse::parse_section(&parsed) else {
                break;
            };
            if section.rows.iter().any(|row| row.minutes == Some(pin)) {
                continue;
            }
            let insert_at = write::insert_index(&section, &buf.lines, pin);
            buf.lines.insert(
                insert_at.min(buf.lines.len()),
                write::format_empty_row(pin),
            );
            buf.trailing = true;
            added.push(SyncAdded {
                at: *at,
                start: *start,
                end: *end,
                minutes: *minutes,
            });
        }
    }

    let refs: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    if let Some(header) = parse::first_gaps_header(&refs) {
        write::drop_empty_section(&mut buf, header);
    }

    if added.is_empty() && pruned.is_empty() {
        return SyncPlan {
            updated: contents.to_string(),
            added,
            pruned,
        };
    }
    SyncPlan {
        updated: buf.render(),
        added,
        pruned,
    }
}

fn pin_u16(at: i64) -> Option<u16> {
    u16::try_from(at).ok().filter(|pin| *pin < 24 * 60)
}

/// Start of each settled gap that is at least the threshold, has no
/// attached authored note, and holds no with-children empty bullet.
fn desired_pins(
    day: &DaySpan,
    rows: &[parse::GapNoteRow],
    settings: SyncSettings,
) -> BTreeMap<i64, (i64, i64, i64)> {
    let mut desired = BTreeMap::new();
    if !settings.tracking() {
        return desired;
    }
    let threshold = settings.threshold();
    for segment in &day.segments {
        let Segment::Gap(gap) = segment else {
            continue;
        };
        if gap.minutes < threshold {
            continue;
        }
        let in_gap = |pin: u16| {
            let pin = i64::from(pin);
            gap.start <= pin && pin < gap.end
        };
        let noted = rows.iter().any(|row| {
            row.kind == GapRowKind::Note && row.minutes.is_some_and(in_gap)
        });
        if noted {
            continue;
        }
        let human = rows.iter().any(|row| {
            row.kind == GapRowKind::Empty
                && row.children_end > row.line_index + 1
                && row.minutes.is_some_and(in_gap)
        });
        if human {
            continue;
        }
        desired.insert(gap.start, (gap.start, gap.end, gap.minutes));
    }
    desired
}

fn prune_reason(
    line: usize,
    tracking: bool,
    empty: &[EmptyBullet],
    stale: &[StaleEmpty],
) -> &'static str {
    if let Some(hit) = stale.iter().find(|bullet| bullet.line == line) {
        return hit.reason.as_str();
    }
    if empty.iter().any(|bullet| bullet.line == line) {
        return if tracking { "off_start" } else { "untracked" };
    }
    "outside"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::adapt_contents;
    use crate::native::day_span::compute::{compute, DaySpanPolicy};
    use chrono::NaiveDate;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).expect("date")
    }

    fn span(note: &str, is_today: bool, now: i64) -> DaySpan {
        let rows = adapt_contents(note);
        let policy = if is_today {
            DaySpanPolicy::today(date(), now, None)
        } else {
            DaySpanPolicy::past(date())
        };
        compute(&rows, &policy)
    }

    fn plan_note(note: &str) -> SyncPlan {
        let day = span(note, false, 0);
        plan(note, &day, SyncSettings::default_tracking())
    }

    #[test]
    fn two_passes_are_a_noop() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830** [t:: 30m]) — A\n",
            "- [x] (**1000-1030** [t:: 30m]) — B\n",
        );
        let first = plan_note(note);
        assert!(!first.is_noop());
        let day = span(&first.updated, false, 0);
        let second =
            plan(&first.updated, &day, SyncSettings::default_tracking());
        assert!(second.is_noop());
        assert_eq!(second.updated, first.updated);
    }

    #[test]
    fn tracking_off_prunes_childless_and_inserts_nothing() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830** [t:: 30m]) — A\n",
            "- [x] (**1000-1030** [t:: 30m]) — B\n",
            "## Gaps\n\n",
            "- **0830**\n",
        );
        let day = span(note, false, 0);
        let settings = SyncSettings {
            track_empty: false,
            note_prompt: NotePrompt::default(),
        };
        let result = plan(note, &day, settings);
        assert!(result.added.is_empty());
        assert_eq!(result.pruned.len(), 1);
        assert_eq!(result.pruned[0].reason, "untracked");
        assert!(!result.updated.contains("## Gaps"));
    }

    #[test]
    fn sync_vectors_match_planner() {
        use super::super::follow_vectors::{
            load_follow_fixture, rust_follow_vectors,
        };
        let fixture = load_follow_fixture().expect("load follow fixture");
        let vectors =
            rust_follow_vectors(&fixture, "sync").expect("sync group");
        assert!(!vectors.is_empty(), "sync group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "plan", "{id}: sync mode is plan");
            let note = str_field(id, &vector.input, "note");
            let date_text = str_field(id, &vector.input, "date");
            let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d")
                .unwrap_or_else(|_| panic!("{id}: bad date"));
            let now = hhmm_to_minutes(id, str_field(id, &vector.input, "now"));
            let is_today = vector.input["is_today"]
                .as_bool()
                .unwrap_or_else(|| panic!("{id}: missing is_today"));
            let track_empty = vector
                .input
                .get("track_empty")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let note_prompt = match vector.input.get("note_prompt") {
                None | Some(serde_json::Value::Null) => NotePrompt::default(),
                Some(serde_json::Value::Number(number)) => {
                    let minutes = number
                        .as_u64()
                        .unwrap_or_else(|| panic!("{id}: note_prompt minutes"));
                    NotePrompt::Minutes(minutes as u16)
                }
                Some(serde_json::Value::String(raw)) if raw == "off" => {
                    NotePrompt::Off
                }
                other => panic!("{id}: bad note_prompt {other:?}"),
            };
            let rows = adapt_contents(note);
            let policy = if is_today {
                DaySpanPolicy::today(date, now, None)
            } else {
                DaySpanPolicy::past(date)
            };
            let day = compute(&rows, &policy);
            let result = plan(
                note,
                &day,
                SyncSettings {
                    track_empty,
                    note_prompt,
                },
            );
            let expected = &vector.expected;
            assert_eq!(
                result.updated,
                str_field(id, expected, "updated"),
                "{id}: updated"
            );
            let expected_added =
                expected["added"].as_array().expect("{id}: added array");
            assert_eq!(
                result.added.len(),
                expected_added.len(),
                "{id}: added count"
            );
            for (actual, expected_added) in
                result.added.iter().zip(expected_added.iter())
            {
                assert_eq!(
                    actual.at,
                    hhmm_to_minutes(id, str_field(id, expected_added, "at")),
                    "{id}: added at"
                );
                assert_eq!(
                    actual.start,
                    hhmm_to_minutes(id, str_field(id, expected_added, "start")),
                    "{id}: added start"
                );
                assert_eq!(
                    actual.end,
                    hhmm_to_minutes(id, str_field(id, expected_added, "end")),
                    "{id}: added end"
                );
                assert_eq!(
                    actual.minutes,
                    expected_added["minutes"]
                        .as_i64()
                        .expect("{id}: added minutes"),
                    "{id}: added minutes"
                );
            }
            let expected_pruned =
                expected["pruned"].as_array().expect("{id}: pruned array");
            assert_eq!(
                result.pruned.len(),
                expected_pruned.len(),
                "{id}: pruned count"
            );
            for (actual, expected_pruned) in
                result.pruned.iter().zip(expected_pruned.iter())
            {
                assert_eq!(
                    actual.at,
                    hhmm_to_minutes(id, str_field(id, expected_pruned, "at")),
                    "{id}: pruned at"
                );
                assert_eq!(
                    actual.reason,
                    str_field(id, expected_pruned, "reason"),
                    "{id}: pruned reason"
                );
            }
        }
    }

    fn hhmm_to_minutes(id: &str, text: &str) -> i64 {
        let (left, right) = text
            .split_once(':')
            .unwrap_or_else(|| panic!("{id}: expected HH:MM, got {text:?}"));
        left.parse::<i64>().expect("hour") * 60
            + right.parse::<i64>().expect("minute")
    }

    fn str_field<'a>(
        id: &str,
        value: &'a serde_json::Value,
        field: &str,
    ) -> &'a str {
        value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{id}: expected string field {field:?}"))
    }
}
