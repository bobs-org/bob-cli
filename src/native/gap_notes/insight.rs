//! Shared “Where the gaps went” aggregation for `bob gaps` and Stats.

use std::collections::BTreeMap;

use serde::Serialize;

use super::join::Join;
use crate::native::day_span::compute::{DaySpan, Segment};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapNoteInsight {
    /// Log Recall's NFC, lowercase, whitespace-collapsed phrase key.
    pub(crate) phrase: String,
    /// Number of note slices assigned to the phrase.
    pub(crate) count: u32,
    /// Minutes assigned to the phrase by the read-time pin join.
    pub(crate) minutes: i64,
}

#[derive(Debug, Default)]
pub(crate) struct GapNoteInsightBuilder {
    phrases: BTreeMap<String, GapNoteInsight>,
    unnoted_count: u32,
    unnoted_minutes: i64,
}

impl GapNoteInsightBuilder {
    /// Add the settled gaps for one day. Today's live tail is intentionally
    /// excluded: Stats aggregates complete displayed days only.
    pub(crate) fn add_day(&mut self, day: &DaySpan, notes: Option<&Join>) {
        for segment in &day.segments {
            let Segment::Gap(gap) = segment else {
                continue;
            };
            let mut attributed = 0_i64;
            if let Some(notes) = notes {
                for note in notes.notes_for_gap(gap.start, gap.end) {
                    let phrase =
                        crate::native::log_history::normalize(&note.text);
                    if phrase.is_empty() || note.minutes <= 0 {
                        continue;
                    }
                    let entry = self
                        .phrases
                        .entry(phrase.clone())
                        .or_insert_with(|| GapNoteInsight {
                            phrase,
                            count: 0,
                            minutes: 0,
                        });
                    entry.count = entry.count.saturating_add(1);
                    entry.minutes = entry.minutes.saturating_add(note.minutes);
                    attributed = attributed.saturating_add(note.minutes);
                }
            }
            let unnoted = gap.minutes.saturating_sub(attributed).max(0);
            if unnoted > 0 {
                self.unnoted_count = self.unnoted_count.saturating_add(1);
                self.unnoted_minutes =
                    self.unnoted_minutes.saturating_add(unnoted);
            }
        }
    }

    /// Phrases rank by attributed minutes; ties are stable by the Log Recall
    /// key. When `limit` is present it applies to phrases, with `unnoted`
    /// always appended after them.
    pub(crate) fn finish(self, limit: Option<usize>) -> Vec<GapNoteInsight> {
        let mut phrases: Vec<_> = self.phrases.into_values().collect();
        phrases.sort_by(|left, right| {
            right
                .minutes
                .cmp(&left.minutes)
                .then_with(|| right.count.cmp(&left.count))
                .then_with(|| left.phrase.cmp(&right.phrase))
        });
        if let Some(limit) = limit {
            phrases.truncate(limit);
        }
        phrases.push(GapNoteInsight {
            phrase: "unnoted".to_string(),
            count: self.unnoted_count,
            minutes: self.unnoted_minutes,
        });
        phrases
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::native::day_span::compute::{
        GapInfo, Quality, SpanInfo, State, TrackedInfo,
    };
    use crate::native::gap_notes::join::AttachedNote;

    #[test]
    fn groups_normalized_note_slices_and_leaves_unnoted_last() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let day = DaySpan {
            date,
            state: State::Closed,
            quality: Quality::Ok,
            span: Some(SpanInfo {
                start: 480,
                end: 600,
                minutes: 120,
            }),
            tracked: TrackedInfo::default(),
            gaps_minutes: 60,
            gaps_count: 2,
            gaps_numbered: 2,
            coverage_bp: None,
            segments: vec![
                Segment::Gap(GapInfo {
                    start: 480,
                    end: 510,
                    minutes: 30,
                    rank: Some(1),
                    segment: None,
                    labelled: false,
                    fill: None,
                }),
                Segment::Gap(GapInfo {
                    start: 540,
                    end: 570,
                    minutes: 30,
                    rank: Some(2),
                    segment: None,
                    labelled: false,
                    fill: None,
                }),
            ],
            live: None,
            warnings: Vec::new(),
        };
        let join = Join {
            attached: vec![(
                480,
                510,
                vec![AttachedNote {
                    at: 480,
                    text: "  LUNCH\twith Sam  ".to_string(),
                    line: 3,
                    start: 480,
                    end: 495,
                    minutes: 15,
                }],
            )],
            ..Join::default()
        };
        let mut builder = GapNoteInsightBuilder::default();
        builder.add_day(&day, Some(&join));
        assert_eq!(
            builder.finish(Some(10)),
            [
                GapNoteInsight {
                    phrase: "lunch with sam".to_string(),
                    count: 1,
                    minutes: 15,
                },
                GapNoteInsight {
                    phrase: "unnoted".to_string(),
                    count: 2,
                    minutes: 45,
                },
            ]
        );
    }
}
