use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

use super::clock::StatsClock;

/// Evaluator output for one calendar day. Formatting, grouping, and
/// rolling medians are added later; evaluators never format UI text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DailyValue {
    pub(crate) date: NaiveDate,
    pub(crate) value: Option<i64>,
    pub(crate) num: Option<i64>,
    pub(crate) den: Option<i64>,
    pub(crate) quality: DataQuality,
    pub(crate) reason: Option<String>,
    pub(crate) provisional: bool,
    /// Blank only because the night that collects this day has not run yet.
    pub(crate) pending: bool,
    pub(crate) parts: BTreeMap<String, BTreeMap<String, i64>>,
    /// Minutes in each part that came from sessions with two or more keys
    /// in that dimension. Empty for count metrics.
    pub(crate) apportioned: BTreeMap<String, BTreeMap<String, i64>>,
    /// Checklist calendar state, set only by checklist evaluators.
    pub(crate) checklist_state: Option<ChecklistState>,
    /// Off-clock amount matching this metric's filters. Worked: minutes
    /// (or counts) the clock excluded. Total: off-clock sub-share of
    /// `value`. Off-clock view and non-Pomodoro metrics leave this empty.
    pub(crate) off_clock: Option<i64>,
    /// Per-dimension off-clock contributions for Total part summaries.
    pub(crate) off_clock_parts: BTreeMap<String, BTreeMap<String, i64>>,
    /// The clock a Pomodoro evaluator measured this value on. Series
    /// builders use it to split values into worked and off-clock sides; every
    /// other metric kind leaves it empty.
    pub(crate) clock: Option<StatsClock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DataQuality {
    Ok,
    Partial,
    Missing,
    NotTracked,
}

/// Daily checklist calendar mark. Aggregated buckets never carry this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChecklistState {
    Met,
    Missed,
    NotDue,
    Missing,
    NotTracked,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_serializes_snake_case() {
        let json = serde_json::to_value(DataQuality::NotTracked).unwrap();
        assert_eq!(json, "not_tracked");
        assert_eq!(
            serde_json::to_value(DataQuality::Partial).unwrap(),
            "partial"
        );
        let mut parts = BTreeMap::new();
        parts.insert(
            "theme".to_string(),
            BTreeMap::from([("GTD".to_string(), 25)]),
        );
        let value = DailyValue {
            date: NaiveDate::from_ymd_opt(2026, 10, 11).unwrap(),
            value: Some(25),
            num: None,
            den: None,
            quality: DataQuality::Ok,
            reason: None,
            provisional: true,
            pending: false,
            parts,
            apportioned: BTreeMap::new(),
            checklist_state: None,
            off_clock: None,
            off_clock_parts: BTreeMap::new(),
            clock: None,
        };
        assert!(value.provisional);
        assert_eq!(value.parts["theme"]["GTD"], 25);
    }
}
