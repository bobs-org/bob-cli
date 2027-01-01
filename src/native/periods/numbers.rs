//! The daily tallies of a period: the `numbers` list of `bob periods show`,
//! its human group, and the tallies line of `bob periods brief`.
//!
//! A period's value is the sum of its finished days, or their mean for a
//! percent. It is worked out on every read and never stored. A day that should have a value but does not is
//! counted in `coverage`, so a total with a hole in it always says so.

use chrono::NaiveDate;
use serde_json::{json, Value};

use super::{
    calendar::{PeriodId, PeriodState},
    children::{child_specs, dates_between, Span},
    report::{self, date_text, DailyMetrics, MetricDays, TypicalRule},
};
use crate::native::{
    config::{
        load_theme_sources_from,
        stats_numbers::{NumberDef, NumberKind},
        StatsConfig,
    },
    stats::{
        clock::StatsClock,
        homes::HomesEngine,
        index::StatsIndex,
        metrics::evaluate_with_homes,
        registry::build_registry,
        series::format_value,
        tally::{self, metric_unit, Cell, Percent, TallyDetail},
        value::DataQuality,
    },
    style::Styler,
};

/// What one number adds up to over one span of days.
#[derive(Debug, Default)]
struct Tally {
    /// Finished, tracked days that are not waiting for their night.
    want: u32,
    /// Wanted days that have a value.
    have: u32,
    /// The sum of the days' values: for a percent tally, of their percents.
    value: Option<i64>,
    last_wanted: Option<NaiveDate>,
    /// Some day is blank only because its night has not run yet.
    waiting: bool,
}

impl Tally {
    /// Today never counts, even when a hand-typed value is already there: a
    /// period adds up finished days only.
    fn over(metric: &MetricDays, span: Span, today: NaiveDate) -> Self {
        let mut tally = Self::default();
        for date in dates_between(span) {
            let Some(point) = metric.points.get(&date) else {
                continue;
            };
            if point.quality == DataQuality::NotTracked {
                continue;
            }
            if point.pending {
                tally.waiting = true;
                continue;
            }
            if date >= today {
                continue;
            }
            tally.want += 1;
            tally.last_wanted = Some(date);
            // A percent's own value is in basis points.
            if let Some(value) = point.num.or(point.value) {
                tally.have += 1;
                tally.value =
                    Some(tally.value.unwrap_or(0).saturating_add(value));
            }
        }
        tally
    }

    fn quality(&self, pending: bool) -> &'static str {
        match (self.have, self.want) {
            (_, 0) if pending => "missing",
            (_, 0) => "not_tracked",
            (0, _) => "missing",
            (have, want) if have < want => "partial",
            _ => "ok",
        }
    }

    fn percent(&self) -> Percent {
        Percent::of(self.value, Some(i64::from(self.have) * 100))
    }

    /// Put the value into a report entry: a count is added up, and a percent
    /// is averaged and drawn as a chip.
    fn write(&self, kind: NumberKind, entry: &mut Value) {
        if kind == NumberKind::Percent {
            let percent = self.percent();
            entry["value"] = json!(percent.whole);
            entry["display"] = json!(percent.display);
            entry["gauge"] = percent.gauge;
        } else {
            entry["value"] = json!(self.value);
            entry["display"] =
                json!(format_value(self.value, metric_unit(kind)));
        }
    }
}

/// The mean of a percent tally's finished days, for comparing periods.
pub(super) fn mean_percent(
    metric: &MetricDays,
    span: Span,
    today: NaiveDate,
) -> Option<i64> {
    let tally = Tally::over(metric, span, today);
    tally::mean_percent(tally.value?, i64::from(tally.have) * 100)
}

/// Every day of `span` is over and has a value.
fn is_complete(metric: &MetricDays, span: Span, today: NaiveDate) -> bool {
    span.end < today
        && dates_between(span).iter().all(|date| {
            metric
                .points
                .get(date)
                .is_some_and(|point| point.value.is_some())
        })
}

/// The configured tallies a report shows, in config order. `stats.hide`
/// drops a tally here as it drops a fact. Hiding a detail only hides its own
/// metric, because its line belongs to the tally.
pub(super) fn visible(config: &StatsConfig) -> Vec<&NumberDef> {
    config
        .numbers
        .numbers
        .iter()
        .filter(|tally| !config.hide.contains(&tally.id))
        .collect()
}

/// Every metric these tallies read, details included.
pub(super) fn metric_ids<'a>(
    tallies: &'a [&NumberDef],
) -> impl Iterator<Item = String> + 'a {
    tallies
        .iter()
        .flat_map(|tally| tally.members())
        .map(|member| member.id.clone())
}

/// The `numbers` list for a period that has started.
pub(super) fn build(
    tallies: &[&NumberDef],
    id: PeriodId,
    span: Span,
    today: NaiveDate,
    daily: &DailyMetrics,
) -> Vec<Value> {
    tallies
        .iter()
        .filter_map(|def| {
            let metric = daily.metrics.get(&def.id)?;
            Some(build_number(def, metric, daily, id, span, today))
        })
        .collect()
}

fn build_number(
    def: &NumberDef,
    metric: &MetricDays,
    daily: &DailyMetrics,
    id: PeriodId,
    span: Span,
    today: NaiveDate,
) -> Value {
    let state = id.state(today);
    let tally = Tally::over(metric, span, today);
    let tracking_can_start = metric.since.is_none_or(|since| since <= span.end);
    let pending = tally.want == 0
        && (tally.waiting
            || (state == PeriodState::Current && tracking_can_start));
    let last_day_waits = metric
        .points
        .get(&span.end)
        .is_some_and(|point| point.pending);
    let through = tally
        .last_wanted
        .filter(|_| state == PeriodState::Current || last_day_waits);
    let since = metric.since.filter(|since| *since > span.start);
    // A total with a hole, or one that started late, has no fair comparison.
    let comparable = match state {
        PeriodState::Closed => is_complete(metric, span, today),
        _ => tally.want > 0 && tally.have == tally.want && since.is_none(),
    };
    let typical = comparable
        .then(|| {
            report::build_typical(
                id,
                &def.id,
                metric,
                today,
                state,
                &TypicalRule {
                    usable: &|prior| is_complete(metric, prior, today),
                    usable_words: "complete",
                    percent: def.kind == NumberKind::Percent,
                },
            )
        })
        .flatten()
        .filter(|typical| typical.value.is_some());
    let bars: Vec<Value> = child_specs(id, span)
        .into_iter()
        .map(|spec| {
            let tally = Tally::over(metric, spec.span, today);
            let pending = tally.want == 0 && tally.waiting;
            let mut bar = json!({
                "id": spec.key(),
                "caption": spec.caption(),
                "quality": tally.quality(pending),
            });
            tally.write(def.kind, &mut bar);
            if pending {
                bar["pending"] = json!(true);
            }
            bar
        })
        .collect();
    let mut entry = json!({
        "id": def.id,
        "label": metric.label.as_deref().unwrap_or(&def.label),
        "quality": tally.quality(pending),
        "coverage": { "have": tally.have, "want": tally.want },
        "through": through.map(date_text),
        "since": since.map(date_text),
        "typical": typical.as_ref().map(report::typical_value),
        "bars": bars,
    });
    tally.write(def.kind, &mut entry);
    if def.kind == NumberKind::Percent {
        entry["kind"] = json!("percent");
    }
    if !def.detail.is_empty() {
        entry["detail"] = json!(tally::details(def, |id| {
            period_cells(daily.metrics.get(id), span, today)
        }));
    }
    if pending {
        entry["pending"] = json!(true);
    }
    entry
}

/// A detail on every day of `span`. Today counts only as waiting.
fn period_cells(
    metric: Option<&MetricDays>,
    span: Span,
    today: NaiveDate,
) -> Vec<Cell> {
    dates_between(span)
        .iter()
        .map(|date| {
            let Some(point) = metric.and_then(|m| m.points.get(date)) else {
                return Cell::NotTracked;
            };
            if *date >= today && !point.pending {
                return Cell::NotTracked;
            }
            Cell::new(point.value, point.quality, point.pending)
        })
        .collect()
}

/// The line under a tally in words, such as `44 queued`. Nothing when the
/// tally itself has no value, because its notes already say why.
fn detail_words(entry: &Value) -> Vec<String> {
    let text = |detail: &Value, key: &str| {
        detail[key].as_str().unwrap_or("").to_string()
    };
    entry["detail"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|_| !entry["value"].is_null())
        .map(|detail| {
            let words = format!(
                "{} {}",
                text(detail, "display"),
                text(detail, "label")
            );
            // The tally's own gap is already in its notes.
            if detail["quality"] == "partial" && entry["quality"] == "ok" {
                format!("{words} (some days missing)")
            } else {
                words
            }
        })
        .collect()
}

/// What a reader must know about a tally besides its value: its details, any
/// gap, the last day included, and how it compares. Empty when there is nothing to
/// add.
fn notes(number: &Value) -> Vec<String> {
    let count = |key: &str| number["coverage"][key].as_u64().unwrap_or(0);
    let (have, want) = (count("have"), count("want"));
    let date = |key: &str| {
        number[key]
            .as_str()
            .and_then(|text| text.parse::<NaiveDate>().ok())
    };
    let mut notes = detail_words(number);
    if number["pending"] == true {
        // Only a collected tally has a day waiting for its night.
        let collected = number["bars"]
            .as_array()
            .is_some_and(|bars| bars.iter().any(|bar| bar["pending"] == true));
        notes.push(
            if collected {
                "not collected yet"
            } else {
                "no finished day yet"
            }
            .to_string(),
        );
    } else if have < want {
        notes.push(format!("{have} of {want} days"));
    }
    if let Some(since) = date("since") {
        let verb = if want == 0 { "tracked since" } else { "since" };
        notes.push(format!("{verb} {}", since.format("%b %-d, %Y")));
    }
    if let Some(through) = date("through") {
        notes.push(format!("through {}", through.format("%a %b %-d")));
    }
    if let Some(words) = number["typical"]["words"].as_str() {
        notes.push(words.to_string());
    }
    notes
}

/// The Tallies group of `bob periods show`, or no lines without tallies.
pub(super) fn human_lines(report: &Value, styler: &Styler) -> Vec<String> {
    let Some(numbers) = report["numbers"].as_array() else {
        return Vec::new();
    };
    let width = |key: &str| {
        numbers
            .iter()
            .filter_map(|number| number[key].as_str())
            .map(|text| text.chars().count())
            .max()
            .unwrap_or(0)
    };
    let (labels, values) = (width("label"), width("display"));
    let mut lines = vec![styler.cyan("Tallies")];
    for number in numbers {
        let label = number["label"].as_str().unwrap_or("");
        let display = number["display"].as_str().unwrap_or("–");
        let notes = notes(number).join(" · ");
        let line = format!("  {label:<labels$}  {display:>values$}");
        lines.push(if notes.is_empty() {
            line
        } else {
            format!("{line}  {}", styler.dim(&notes))
        });
    }
    lines
}

/// A period brief's tallies, from its report.
pub(super) fn period_brief(report: &Value) -> Option<Value> {
    let rows = report["numbers"]
        .as_array()?
        .iter()
        .filter(|number| number["quality"] != "not_tracked")
        .map(|number| {
            json!({
                "label": number["label"],
                "display": number["display"],
                "notes": notes(number),
            })
        })
        .collect::<Vec<_>>();
    (!rows.is_empty()).then(|| json!({ "label": "Numbers", "rows": rows }))
}

/// A day brief's tallies. Today has none of its own, so its brief carries
/// yesterday's and says so.
pub(super) fn day_brief(
    index: &StatsIndex,
    config: &StatsConfig,
    day: NaiveDate,
    today: NaiveDate,
) -> Option<Value> {
    let tallies = visible(config);
    if tallies.is_empty() || day > today {
        return None;
    }
    let (day, label) = if day == today {
        let yesterday = today.pred_opt()?;
        let label = format!("Yesterday's numbers ({})", date_text(yesterday));
        (yesterday, label)
    } else {
        (day, "Numbers".to_string())
    };
    let registry = build_registry(config);
    let homes = HomesEngine::new(index);
    let themes = load_theme_sources_from(&config.path);
    let on_day = |id: &str| {
        evaluate_with_homes(
            registry.get(id)?,
            index,
            &[day],
            today,
            config.since,
            &homes,
            StatsClock::default(),
            &themes,
        )?
        .values
        .pop()
    };
    let rows = tallies
        .iter()
        .filter_map(|def| {
            let value = on_day(&def.id)?;
            let (number, display) = if def.kind == NumberKind::Percent {
                let percent = Percent::of(value.num, value.den);
                (percent.whole, percent.display)
            } else {
                let unit = metric_unit(def.kind);
                (value.value, format_value(value.value, unit))
            };
            let detail: Vec<TallyDetail> = tally::details(def, |id| {
                vec![on_day(id).as_ref().map_or(Cell::NotTracked, Cell::from)]
            });
            let mut notes = detail_words(&json!({
                "value": number,
                "quality": value.quality,
                "detail": detail,
            }));
            notes.extend(value.reason);
            (value.quality != DataQuality::NotTracked).then(|| {
                json!({
                    "label": def.label,
                    "display": display,
                    "notes": notes,
                })
            })
        })
        .collect::<Vec<_>>();
    (!rows.is_empty()).then(
        || json!({ "label": label, "date": date_text(day), "rows": rows }),
    )
}

/// The one Markdown line of a brief's tallies. The JSON label keeps its first
/// wording, because every JSON change only adds.
pub(super) fn brief_line(numbers: &Value) -> String {
    let rows = numbers["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let notes = row["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            let text = format!(
                "{} {}",
                row["label"].as_str().unwrap_or(""),
                row["display"].as_str().unwrap_or("–"),
            );
            if notes.is_empty() {
                text
            } else {
                format!("{text} ({notes})")
            }
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let label = numbers["label"]
        .as_str()
        .unwrap_or("")
        .replace("Numbers", "Tallies")
        .replace("numbers", "tallies");
    format!("- {label}: {rows}\n")
}
