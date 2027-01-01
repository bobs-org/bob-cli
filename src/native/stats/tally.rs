//! What daily tallies add to a report: a percent's whole number and chip, and
//! the line of details under a tally.
//!
//! A day and a period share these rules. A percent is always the mean of its
//! days, a detail is their sum, and a detail with `per` divides two sums. An
//! unknown input stays unknown and is never read as zero.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;
use serde_json::Value;

use super::{
    registry::MetricUnit,
    report::{GroupName, SeriesPoint, TypicalRelation},
    series::{format_value, DateSpan, MetricSeries, ResolvedRange},
    typical::add_percent_typical_days,
    value::{DailyValue, DataQuality},
};
use crate::native::{
    agents::capacity::gauge,
    config::stats_numbers::{NumberDef, NumberKind},
};

/// A percent mean in millionths of a percent, so that taking a median or a
/// difference does not round twice.
pub(crate) const MEAN_SCALE: i64 = 100_000_000;

/// A percent as readers see it. `num` over `den` is the share: a stored
/// percent over 100, or the sum of some over 100 for each day.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Percent {
    pub(crate) whole: Option<i64>,
    pub(crate) display: String,
    /// The chip's fill and step, or null without a value.
    pub(crate) gauge: Value,
}

impl Percent {
    pub(crate) fn of(num: Option<i64>, den: Option<i64>) -> Self {
        let mean = num
            .zip(den)
            .filter(|(_, den)| *den > 0)
            .map(|(num, den)| num as f64 / (den as f64 / 100.0));
        let whole = mean.and_then(|mean| gauge::whole_percent(mean, 100.0));
        Self {
            whole: whole.map(|whole| i64::try_from(whole).unwrap_or(i64::MAX)),
            display: gauge::display(whole),
            gauge: mean
                .and_then(|mean| gauge::gauge(mean, 100.0))
                .and_then(|gauge| serde_json::to_value(gauge).ok())
                .unwrap_or(Value::Null),
        }
    }

    pub(crate) fn from_mean(mean: i64) -> Self {
        Self::of(Some(mean), Some(MEAN_SCALE))
    }
}

/// The mean share `num` over `den` at [`MEAN_SCALE`].
pub(crate) fn mean_percent(num: i64, den: i64) -> Option<i64> {
    let scaled = divide(
        i128::from(num).saturating_mul(i128::from(MEAN_SCALE)),
        i128::from(den),
    )?;
    Some(i64::try_from(scaled).unwrap_or(i64::MAX))
}

/// How two percents compare as displayed, so the words never contradict the
/// numbers beside them, with the gap in points.
pub(crate) fn compare_percents(
    current: &Percent,
    typical: &Percent,
) -> Option<(TypicalRelation, String)> {
    let points = current.whole?.saturating_sub(typical.whole?);
    let relation = match points {
        0 => TypicalRelation::Equal,
        1.. => TypicalRelation::Above,
        _ => TypicalRelation::Below,
    };
    let noun = if points.abs() == 1 { "point" } else { "points" };
    Some((relation, format!("{} {noun}", points.abs())))
}

/// Nearest whole quotient of two values of zero or more, ties up. `None`
/// when there is nothing to divide by.
fn divide(num: i128, den: i128) -> Option<i128> {
    (den > 0).then(|| {
        num.saturating_mul(2).saturating_add(den) / den.saturating_mul(2)
    })
}

/// One entry of the line under a tally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TallyDetail {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) value: Option<i64>,
    pub(crate) display: String,
    pub(crate) quality: &'static str,
}

/// What a tally's own point says besides its value. Left out of every other
/// metric.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct TallyPoint {
    /// Percent tallies only; null without a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gauge: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) detail: Vec<TallyDetail>,
}

/// One property on one day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cell {
    NotTracked,
    /// Blank only because its night has not run yet.
    Pending,
    Blank,
    Value(i64),
}

impl Cell {
    pub(crate) fn new(
        value: Option<i64>,
        quality: DataQuality,
        pending: bool,
    ) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None if quality == DataQuality::NotTracked => Self::NotTracked,
            None if pending => Self::Pending,
            None => Self::Blank,
        }
    }

    fn value(self) -> Option<i64> {
        match self {
            Self::Value(value) => Some(value),
            _ => None,
        }
    }
}

impl From<&DailyValue> for Cell {
    fn from(day: &DailyValue) -> Self {
        Self::new(day.value, day.quality, day.pending)
    }
}

/// How complete a value is over its days. `have` counts the days that
/// supplied it.
fn quality_of(cells: &[Cell], have: usize) -> &'static str {
    let want = cells
        .iter()
        .filter(|cell| matches!(cell, Cell::Blank | Cell::Value(_)))
        .count();
    match (have, want) {
        (_, 0) if cells.contains(&Cell::Pending) => "missing",
        (_, 0) => "not_tracked",
        (0, _) => "missing",
        (have, want) if have < want => "partial",
        _ => "ok",
    }
}

fn sum(values: impl Iterator<Item = i64>) -> Option<i64> {
    values.fold(None, |sum: Option<i64>, value| {
        Some(sum.unwrap_or(0).saturating_add(value))
    })
}

/// The line under `tally` for one or more days, in config order. `cells`
/// gives a detail's value on each of those days, always in the same order.
///
/// A quotient is left out when its divisor is zero or unknown. Otherwise it
/// pools only the days that have both inputs, so a day without one cannot
/// move the average, and its quality says that a day is missing.
pub(crate) fn details(
    tally: &NumberDef,
    cells: impl Fn(&str) -> Vec<Cell>,
) -> Vec<TallyDetail> {
    tally
        .detail
        .iter()
        .filter_map(|detail| {
            let own = cells(&detail.id);
            let (value, quality) = match &detail.per {
                None => {
                    let values = own.iter().filter_map(|cell| cell.value());
                    let have = values.clone().count();
                    (sum(values), quality_of(&own, have))
                }
                Some(per) => quotient(&own, &cells(per))?,
            };
            let unit = match detail.kind {
                NumberKind::Minutes => MetricUnit::Minutes,
                _ => MetricUnit::Count,
            };
            Some(TallyDetail {
                id: detail.id.clone(),
                label: detail.label.clone(),
                value,
                display: format_value(value, unit),
                quality,
            })
        })
        .collect()
}

fn quotient(own: &[Cell], per: &[Cell]) -> Option<(Option<i64>, &'static str)> {
    sum(per.iter().filter_map(|cell| cell.value()))
        .filter(|total| *total > 0)?;
    let both: Vec<(i64, i64)> = own
        .iter()
        .zip(per)
        .filter_map(|(own, per)| own.value().zip(per.value()))
        .collect();
    let total = |side: fn(&(i64, i64)) -> i64| {
        both.iter().map(side).map(i128::from).sum::<i128>()
    };
    let value = divide(total(|pair| pair.0), total(|pair| pair.1))
        .map(|value| i64::try_from(value).unwrap_or(i64::MAX));
    let have = if value.is_some() { both.len() } else { 0 };
    Some((value, quality_of(per, have)))
}

/// The unit a tally or detail is measured in as a metric.
pub(crate) fn metric_unit(kind: NumberKind) -> MetricUnit {
    match kind {
        NumberKind::Count => MetricUnit::Count,
        // A percent is a share of 100, so several days pool to their mean.
        NumberKind::Percent => MetricUnit::Ratio,
        NumberKind::Minutes => MetricUnit::Minutes,
    }
}

/// Add a tally's chip, details, and percent wording to its finished series.
/// `days` holds the daily values of the tally and of each detail.
pub(crate) fn decorate(
    series: &mut MetricSeries,
    tally: &NumberDef,
    days: &BTreeMap<&str, &[DailyValue]>,
    range: &ResolvedRange,
) {
    let percent = tally.kind == NumberKind::Percent;
    if !percent && tally.detail.is_empty() {
        return;
    }
    let by_date: BTreeMap<(&str, NaiveDate), Cell> = days
        .iter()
        .flat_map(|(id, days)| {
            days.iter().map(|day| ((*id, day.date), day.into()))
        })
        .collect();
    let own = days.get(tally.id.as_str()).copied().unwrap_or_default();
    for point in series
        .points
        .iter_mut()
        .chain(&mut series.prior_points)
        .chain(&mut series.daily_points)
    {
        decorate_point(point, tally, &by_date);
    }
    if !percent {
        return;
    }
    if range.group == GroupName::Day {
        add_percent_typical_days(&mut series.points, own);
    }
    let pooled = |span: Option<DateSpan>| {
        let days: Vec<_> = own
            .iter()
            .filter(|day| !day.provisional && day.value.is_some())
            .filter(|day| {
                span.is_some_and(|span| {
                    (span.start..=span.end).contains(&day.date)
                })
            })
            .collect();
        Percent::of(
            sum(days.iter().filter_map(|day| day.num)),
            sum(days.iter().filter_map(|day| day.den)),
        )
        .display
    };
    series.summary.headline.display = pooled(range.complete);
    if let Some(prior) = &mut series.summary.prior {
        prior.headline.display = pooled(range.prior);
    }
}

fn decorate_point(
    point: &mut SeriesPoint,
    tally: &NumberDef,
    cells: &BTreeMap<(&str, NaiveDate), Cell>,
) {
    let mut extra = TallyPoint::default();
    if tally.kind == NumberKind::Percent {
        let percent = Percent::of(point.num, point.den);
        point.display = percent.display;
        extra.gauge = Some(percent.gauge);
    }
    // A bucket of several days is drawn as a bar, which has no line.
    if point.date == point.end {
        extra.detail = details(tally, |id| {
            vec![cells
                .get(&(id, point.date))
                .copied()
                .unwrap_or(Cell::NotTracked)]
        });
    }
    point.tally = Some(extra);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail(id: &str, kind: NumberKind, per: Option<&str>) -> NumberDef {
        NumberDef {
            id: id.to_string(),
            label: id.to_string(),
            kind,
            origin: None,
            since: None,
            is_detail: false,
            per: per.map(str::to_string),
            detail: Vec::new(),
        }
    }

    /// The line for these queue counts and wait minutes, one pair per day.
    fn line(days: &[(Cell, Cell)]) -> Vec<(Option<i64>, String, &'static str)> {
        let mut tally = detail("capacity", NumberKind::Percent, None);
        tally.detail = vec![
            detail("wait", NumberKind::Minutes, Some("queued")),
            detail("queued", NumberKind::Count, None),
        ];
        details(&tally, |id| {
            days.iter()
                .map(
                    |(queued, wait)| if id == "wait" { *wait } else { *queued },
                )
                .collect()
        })
        .into_iter()
        .map(|entry| (entry.value, entry.display, entry.quality))
        .collect()
    }

    use Cell::{Blank, NotTracked, Pending, Value as V};

    #[test]
    fn a_quotient_divides_sums_and_never_averages_days() {
        // 1 agent waited 100 minutes and 9 waited 20 between them: 12 each,
        // not the mean of 100 and 2.
        assert_eq!(
            line(&[(V(1), V(100)), (V(9), V(20))]),
            [
                (Some(12), "12m".into(), "ok"),
                (Some(10), "10".into(), "ok")
            ]
        );
        assert_eq!(line(&[(V(44), V(7680))])[0].1, "2h 55m");
        // Ties round up.
        assert_eq!(line(&[(V(2), V(5))])[0].0, Some(3));
        assert_eq!(line(&[(V(3), V(4))])[0].0, Some(1));
    }

    #[test]
    fn a_zero_or_unknown_divisor_leaves_the_quotient_out() {
        assert_eq!(line(&[(V(0), V(0))]), [(Some(0), "0".into(), "ok")]);
        assert_eq!(line(&[(Blank, V(9))]), [(None, "–".into(), "missing")]);
        assert_eq!(
            line(&[(Pending, Pending)]),
            [(None, "–".into(), "missing")]
        );
        assert_eq!(
            line(&[(NotTracked, NotTracked)]),
            [(None, "–".into(), "not_tracked")]
        );
    }

    #[test]
    fn a_missing_wait_cannot_lower_the_average() {
        assert_eq!(
            line(&[(V(2), V(60)), (V(10), Blank), (Pending, Pending)]),
            [
                (Some(30), "30m".into(), "partial"),
                (Some(12), "12".into(), "ok"),
            ]
        );
        assert_eq!(line(&[(V(4), Blank)])[0], (None, "–".into(), "missing"));
        // The only complete day queued nobody, so the average is unknown.
        assert_eq!(
            line(&[(V(0), V(0)), (V(4), Blank)])[0],
            (None, "–".into(), "missing")
        );
    }

    #[test]
    fn percents_match_the_shared_chip_fixture() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/capacity/percent-gauge.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            // A stored percent is whole and over 100.
            let used = case["used"].as_f64();
            if case["limit"].as_f64().is_some_and(|limit| limit != 100.0)
                || used.is_some_and(|used| used.fract() != 0.0)
            {
                continue;
            }
            let percent = Percent::of(used.map(|used| used as i64), Some(100));
            assert_eq!(percent.display, case["display"], "{case}");
            assert_eq!(percent.gauge, case["gauge"], "{case}");
        }
        // A mean keeps its fraction for the chip only.
        let mean = Percent::of(Some(200), Some(300));
        assert_eq!(
            (mean.whole, mean.gauge["step"].clone()),
            (Some(67), 3.into())
        );
        assert_eq!(mean.gauge["fill"].as_f64(), Some(0.6666666666666667));
        // 299 of 300 is nearly full, never full.
        assert_eq!(Percent::of(Some(299), Some(300)).display, "99%");
    }

    #[test]
    fn percents_compare_as_they_are_displayed() {
        let compare = |current, typical| {
            compare_percents(
                &Percent::of(Some(current), Some(200)),
                &Percent::of(Some(typical), Some(200)),
            )
            .unwrap()
        };
        assert_eq!(compare(132, 131).0, TypicalRelation::Equal);
        assert_eq!(
            compare(132, 120),
            (TypicalRelation::Above, "6 points".into())
        );
        assert_eq!(
            compare(118, 120),
            (TypicalRelation::Below, "1 point".into())
        );
    }
}
