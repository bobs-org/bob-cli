use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

use super::tally::TallyPoint;
use super::value::{ChecklistState, DataQuality};
use crate::native::{
    pomodoro_homes::{HomeHueSource, HomeKind, Homes, Hue},
    pomodoro_themes::ThemeRef,
};

pub(crate) const SCHEMA_VERSION: u32 = 1;

/// Schema-1 success report. Dates serialize as ISO strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StatsReport {
    pub(crate) ok: bool,
    pub(crate) schema_version: u32,
    #[serde(serialize_with = "iso_date")]
    pub(crate) today: NaiveDate,
    pub(crate) range: RangeReport,
    pub(crate) clock: ClockReport,
    pub(crate) metrics: Vec<MetricReport>,
    /// The daily tallies among `metrics`, in `stats.numbers` order. Omitted
    /// when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) numbers: Vec<NumberReport>,
    pub(crate) health: HealthReport,
    pub(crate) warnings: Vec<StatsWarning>,
    /// Catalog of every home key used in the report. Omitted when empty.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) homes: BTreeMap<String, HomeCatalogEntry>,
    /// Theme hue metadata for the theme dimensions present in the report.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) theme_hues: BTreeMap<String, ThemeRef>,
    /// Closed sessions in the display window. Omitted when empty; present
    /// when the report includes at least one pomodoro metric.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) sessions: Vec<SessionFact>,
    /// Complete-window Gap Time breakdowns. Always present; clock-independent.
    pub(crate) gap_time: GapTimeReport,
    /// Bounded shared day-span blocks, newest 35 eligible days, chronological.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) day_spans: Vec<serde_json::Value>,
    /// True when eligible day-span blocks were dropped by the 35-block cap.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) day_spans_truncated: bool,
}

/// One configured daily tally. Its values are in the metric of the same ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NumberReport {
    pub(crate) id: String,
    pub(crate) label: String,
    /// False for a tally typed by hand.
    pub(crate) collected: bool,
    /// `percent` for an average drawn as a chip. Omitted for a count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RangeReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) preset: Option<String>,
    pub(crate) offset: u32,
    #[serde(serialize_with = "iso_date")]
    pub(crate) start: NaiveDate,
    #[serde(serialize_with = "iso_date")]
    pub(crate) end: NaiveDate,
    pub(crate) days: u32,
    pub(crate) includes_today: bool,
    pub(crate) group: GroupName,
    pub(crate) label: String,
    /// Canonical period id when the range came from a period note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) period: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prior: Option<PriorRange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GroupName {
    Day,
    Week,
    Month,
    Quarter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PriorRange {
    #[serde(serialize_with = "iso_date")]
    pub(crate) start: NaiveDate,
    #[serde(serialize_with = "iso_date")]
    pub(crate) end: NaiveDate,
    pub(crate) label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MetricReport {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) kind: String,
    pub(crate) unit: String,
    pub(crate) direction: String,
    pub(crate) color: String,
    pub(crate) source: String,
    pub(crate) origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "iso_date_opt")]
    pub(crate) since: Option<NaiveDate>,
    pub(crate) definition: String,
    pub(crate) limits: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) parameters: Option<MetricParameters>,
    pub(crate) summary: MetricSummary,
    pub(crate) chart: ChartBand,
    pub(crate) points: Vec<SeriesPoint>,
    pub(crate) prior_points: Vec<SeriesPoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) daily_points: Vec<SeriesPoint>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) parts_summary: BTreeMap<String, Vec<PartSummary>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) chores: Vec<ChoreSummary>,
    pub(crate) warnings: Vec<StatsWarning>,
}

/// Quartiles of the displayed chart buckets, labeled by grouping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChartBand {
    pub(crate) group: GroupName,
    pub(crate) p25: Option<i64>,
    pub(crate) p75: Option<i64>,
}

/// Per-chore period totals over complete visible days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChoreSummary {
    pub(crate) key: String,
    pub(crate) met: u32,
    pub(crate) due: u32,
    pub(crate) display: String,
}

/// Kind-specific validated parameters retained for the metrics catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MetricParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) measure: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) themes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) exclude_themes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) exclude_in: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) event: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags_any: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags_all: Vec<String>,
    #[serde(rename = "in", skip_serializing_if = "Vec::is_empty")]
    pub(crate) in_notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) task_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recurring: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    pub(crate) match_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) field_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expr: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) select: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tiers: Option<JournalTiersJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clock: Option<String>,
    /// The `stats.collect` source of a collected daily tally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) collected_from: Option<String>,
}

/// Top-level clock object: the request lens, adoption date, and window totals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub(crate) struct ClockReport {
    pub(crate) value: String,
    pub(crate) label: String,
    #[serde(serialize_with = "iso_date_opt")]
    pub(crate) since: Option<NaiveDate>,
    pub(crate) options: Vec<ClockOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClockOption {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) description: String,
    pub(crate) minutes: i64,
    pub(crate) display: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(crate) enum JournalTiersJson {
    Named(String),
    List(Vec<String>),
}

/// One side of a clock breakdown, in the metric's own unit (minutes or
/// sessions) and formatted by Bob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClockComponent {
    pub(crate) value: i64,
    pub(crate) display: String,
}

/// A Pomodoro value split by session clock. The two components are the
/// worked and off-clock sides of the same population, so for a Total value
/// they add up to the value. Total sums session minutes and can overlap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClockBreakdown {
    pub(crate) worked: ClockComponent,
    pub(crate) off_clock: ClockComponent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MetricSummary {
    pub(crate) headline: Headline,
    pub(crate) total: Option<ValueDisplay>,
    /// Worked and off-clock sides of exactly the complete-day population
    /// behind `total`. The headline is a median and is never decomposed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) total_clock_breakdown: Option<ClockBreakdown>,
    pub(crate) mean: Option<i64>,
    pub(crate) p25: Option<i64>,
    pub(crate) p75: Option<i64>,
    pub(crate) days_with_data: u32,
    pub(crate) days_met: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) prior: Option<PriorHeadline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) delta: Option<Delta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Headline {
    pub(crate) value: Option<i64>,
    pub(crate) display: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) suffix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stat: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ValueDisplay {
    pub(crate) value: Option<i64>,
    pub(crate) display: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PriorHeadline {
    pub(crate) headline: Headline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Delta {
    pub(crate) display: String,
    pub(crate) words: String,
    pub(crate) sign: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TypicalRelation {
    Above,
    Below,
    Equal,
}

/// The median of the seven days before a day-grouped point, with the words
/// the Day strip paints under each numeric fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TypicalDay {
    #[serde(serialize_with = "iso_date")]
    pub(crate) start: NaiveDate,
    #[serde(serialize_with = "iso_date")]
    pub(crate) end: NaiveDate,
    pub(crate) days: u32,
    pub(crate) value: Option<i64>,
    pub(crate) display: String,
    pub(crate) relation: Option<TypicalRelation>,
    pub(crate) words: String,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SeriesPoint {
    #[serde(serialize_with = "iso_date")]
    pub(crate) date: NaiveDate,
    #[serde(serialize_with = "iso_date")]
    pub(crate) end: NaiveDate,
    pub(crate) value: Option<i64>,
    pub(crate) display: String,
    pub(crate) quality: DataQuality,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    pub(crate) provisional: bool,
    /// A collected daily tally that is blank only because its night has not
    /// run yet. `quality` stays `missing`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) pending: bool,
    pub(crate) rolling_median: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) typical: Option<TypicalDay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) num: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) den: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) partial: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) parts: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) parts_display: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) apportioned: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) checklist_state: Option<ChecklistState>,
    #[serde(skip_serializing_if = "is_none_or_zero_i64")]
    pub(crate) off_clock: Option<i64>,
    /// Present on valid Total points, and on Worked points with excluded
    /// off-clock time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clock_breakdown: Option<ClockBreakdown>,
    /// Total points only: the same parts as `parts`, split by clock.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) parts_clock_breakdown:
        BTreeMap<String, BTreeMap<String, ClockBreakdown>>,
    /// The chip and details of a daily tally that has them.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub(crate) tally: Option<TallyPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PartSummary {
    pub(crate) key: String,
    pub(crate) value: i64,
    pub(crate) display: String,
    pub(crate) share: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) apportioned: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) apportioned_display: Option<String>,
    #[serde(skip_serializing_if = "is_none_or_zero_i64")]
    pub(crate) off_clock: Option<i64>,
    /// Total parts only: this part split into worked and off-clock sides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clock_breakdown: Option<ClockBreakdown>,
}

/// One closed Pomodoro in the display window. Facts, not metric values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SessionFact {
    #[serde(serialize_with = "iso_date")]
    pub(crate) date: NaiveDate,
    pub(crate) path: String,
    pub(crate) line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) time_range: Option<String>,
    pub(crate) minutes: Option<u32>,
    pub(crate) minutes_display: String,
    pub(crate) quality: DataQuality,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    /// True for off-clock rows. Omitted for worked rows; the nested
    /// homes object keeps deprecated `untracked` beside `off_clock`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) off_clock: bool,
    pub(crate) homes: Homes,
}

/// One derived home used anywhere in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct HomeCatalogEntry {
    pub(crate) label: String,
    pub(crate) kind: HomeKind,
    pub(crate) area: Option<String>,
    pub(crate) subarea: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) hue: Option<Hue>,
    /// R8: `color`, `muted` (grey: `hue` is null on purpose), or `hash`.
    /// Omitted for buckets and arealess homes without a slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hue_source: Option<HomeHueSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) project_label: Option<String>,
    pub(crate) root_parent: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HealthReport {
    pub(crate) journal: JournalHealthReport,
    pub(crate) tasks: TaskHealthReport,
    pub(crate) homes: HomesHealthReport,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn is_none_or_zero_i64(value: &Option<i64>) -> bool {
    value.is_none_or(|minutes| minutes == 0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct HomesHealthReport {
    pub(crate) unlinked_minutes: u32,
    pub(crate) unlinked_sessions: u32,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) untracked_sessions: u32,
    /// Closed off-clock sessions in the window. Kept equal to deprecated
    /// `untracked_sessions` through the compatibility window.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) off_clock_sessions: u32,
    /// Closed timed sessions with no duration key (bare spans).
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) unstamped_sessions: u32,
    /// Closed timed sessions carrying both `[t::]` and `[off::]`.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) clock_conflicts: u32,
    /// Keyed rows whose key disagrees with the verdict recomputed from
    /// their fully resolved counted Task Links.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) clock_drift: u32,
    /// Minutes covered by two or more closed timed sessions. Totals never
    /// subtract this; it only describes the overlap.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) overlap_minutes: u32,
    /// Bounded detail sample of overlapping pairs (at most 50, kept
    /// during the sweep). The aggregate `overlap_minutes` stays exact
    /// when details are capped: it sweeps the union covered twice, so a
    /// triple overlap never inflates it the way a pairwise listing would.
    /// Cross-note pairs add `paths` aligned with `lines`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) overlaps: Vec<OverlapReport>,
    pub(crate) unfiled_links: u32,
    pub(crate) ambiguous_links: u32,
    pub(crate) unresolved_links: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) area_color_invalid: Vec<HomeLintReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) note_offclock_invalid: Vec<HomeLintReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) note_offclock_ignored: Vec<HomeLintReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) note_offclock_shadowed: Vec<HomeLintReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) hue_collisions: Vec<HueCollisionReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) root_field_invalid: Vec<RootFieldInvalidReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) root_field_not_root: Vec<RootFieldNotRootReport>,
    /// Timed open Pomodoros in the displayed window strictly before today.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub(crate) open_past_pomodoros: u32,
    /// Detail sample of forgotten open rows (at most 50). The count stays exact.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) open_past_pomodoro_rows: Vec<OpenPastPomodoroRow>,
}

/// One forgotten open timed Pomodoro on a past day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OpenPastPomodoroRow {
    #[serde(serialize_with = "iso_date")]
    pub(crate) date: NaiveDate,
    pub(crate) path: String,
    pub(crate) line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) time_range: Option<String>,
}

/// Complete-window Gap Time summaries over complete displayed days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapTimeReport {
    pub(crate) by_hour: Vec<GapHourBucket>,
    pub(crate) by_size: Vec<GapSizeBucket>,
    pub(crate) top_gaps: Vec<TopGap>,
    pub(crate) by_note: Vec<crate::native::gap_notes::insight::GapNoteInsight>,
}

/// Gap-size part keys and labels, longest-first bucket order.
pub(crate) const GAP_SIZE_SPECS: &[GapSizeSpec] = &[
    GapSizeSpec {
        key: "under_15m",
        label: "Under 15m",
        max_exclusive: 15,
    },
    GapSizeSpec {
        key: "15m_to_1h",
        label: "15m–1h",
        max_exclusive: 60,
    },
    GapSizeSpec {
        key: "1h_to_3h",
        label: "1–3h",
        max_exclusive: 180,
    },
    GapSizeSpec {
        key: "3h_plus",
        label: "3h+",
        max_exclusive: i64::MAX,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GapSizeSpec {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) max_exclusive: i64,
}

impl GapTimeReport {
    pub(crate) fn empty() -> Self {
        Self {
            by_hour: (0..24).map(GapHourBucket::empty).collect(),
            by_size: GapSizeBucket::all_empty(),
            top_gaps: Vec::new(),
            by_note: vec![crate::native::gap_notes::insight::GapNoteInsight {
                phrase: "unnoted".to_string(),
                count: 0,
                minutes: 0,
            }],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapHourBucket {
    pub(crate) hour: u8,
    pub(crate) tracked: i64,
    pub(crate) gaps: i64,
    pub(crate) coverage_bp: Option<u32>,
    pub(crate) display: GapHourDisplay,
}

impl GapHourBucket {
    fn empty(hour: u8) -> Self {
        Self {
            hour,
            tracked: 0,
            gaps: 0,
            coverage_bp: None,
            display: GapHourDisplay {
                tracked: super::series::format_minutes(0),
                gaps: super::series::format_minutes(0),
                coverage: "–".to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapHourDisplay {
    pub(crate) tracked: String,
    pub(crate) gaps: String,
    pub(crate) coverage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapSizeBucket {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) minutes: i64,
    pub(crate) count: u32,
    pub(crate) display: String,
}

impl GapSizeBucket {
    fn all_empty() -> Vec<Self> {
        GAP_SIZE_SPECS
            .iter()
            .map(|spec| Self {
                key: spec.key.to_string(),
                label: spec.label.to_string(),
                minutes: 0,
                count: 0,
                display: super::series::format_minutes(0),
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TopGap {
    #[serde(serialize_with = "iso_date")]
    pub(crate) date: NaiveDate,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) minutes: i64,
    pub(crate) display: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<TopGapNote>,
}

/// One attached Gap Note on a [`TopGap`], matching `segments[].notes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TopGapNote {
    pub(crate) at: String,
    pub(crate) text: String,
    pub(crate) line: i64,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct HomeLintReport {
    pub(crate) path: String,
    pub(crate) raw: String,
    /// The frontmatter key that caused the lint. Additive and optional
    /// so older reports still parse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
}

/// One overlapping pair of closed timed sessions. At most 50 entries are
/// reported; see `HomesHealthReport::overlaps`. `date` is the earlier
/// source note's ledger date. `paths` is present only for a cross-note
/// pair and is aligned with `lines`, ordered by source date then line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OverlapReport {
    #[serde(serialize_with = "iso_date")]
    pub(crate) date: NaiveDate,
    pub(crate) lines: Vec<u32>,
    pub(crate) minutes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RootFieldInvalidReport {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) raw: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RootFieldNotRootReport {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) raw: String,
    pub(crate) root: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct HueCollisionReport {
    pub(crate) hue: Hue,
    pub(crate) areas: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct JournalHealthReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "iso_date_opt")]
    pub(crate) since: Option<NaiveDate>,
    pub(crate) malformed_lines: u32,
    pub(crate) hosts: Vec<JournalHostReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct JournalHostReport {
    pub(crate) host: String,
    pub(crate) events: u32,
    pub(crate) last_ts: String,
    #[serde(serialize_with = "iso_date")]
    pub(crate) last_day: NaiveDate,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct TaskHealthReport {
    pub(crate) invalid_dates: u32,
    pub(crate) closed_without_date: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) missing_created: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StatsWarning {
    pub(crate) code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) metric: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "iso_date_opt")]
    pub(crate) date: Option<NaiveDate>,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StatsErrorEnvelope {
    pub(crate) ok: bool,
    pub(crate) schema_version: u32,
    pub(crate) error: ErrorBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ErrorBody {
    pub(crate) code: String,
    pub(crate) message: String,
}

fn iso_date<S>(date: &NaiveDate, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(&date.format("%Y-%m-%d").to_string())
}

fn iso_date_opt<S>(
    date: &Option<NaiveDate>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match date {
        Some(date) => iso_date(date, serializer),
        None => serializer.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn success_report_matches_schema_one_shape() {
        let mut parts = BTreeMap::new();
        parts.insert(
            "theme".to_string(),
            BTreeMap::from([("GTD".to_string(), 25)]),
        );
        let mut parts_summary = BTreeMap::new();
        parts_summary.insert(
            "theme".to_string(),
            vec![PartSummary {
                key: "SASE".to_string(),
                value: 3330,
                display: "55h 30m".to_string(),
                share: "41%".to_string(),
                label: None,
                apportioned: None,
                apportioned_display: None,
                off_clock: None,
                clock_breakdown: None,
            }],
        );
        let report = StatsReport {
            ok: true,
            schema_version: SCHEMA_VERSION,
            today: date(2026, 10, 11),
            range: RangeReport {
                preset: Some("4w".to_string()),
                offset: 0,
                start: date(2026, 9, 13),
                end: date(2026, 10, 10),
                days: 28,
                includes_today: true,
                group: GroupName::Day,
                label: "Sep 13 – Oct 10".to_string(),
                period: None,
                prior: Some(PriorRange {
                    start: date(2026, 8, 16),
                    end: date(2026, 9, 12),
                    label: "Aug 16 – Sep 12".to_string(),
                }),
            },
            clock: ClockReport::default(),
            numbers: Vec::new(),
            metrics: vec![MetricReport {
                id: "worked".to_string(),
                label: "Worked".to_string(),
                kind: "pomodoro".to_string(),
                unit: "minutes".to_string(),
                direction: "up".to_string(),
                color: "orange".to_string(),
                source: "derived".to_string(),
                origin: "builtin".to_string(),
                since: Some(date(2026, 6, 1)),
                definition: "Minutes in closed Pomodoros.".to_string(),
                limits: vec![
                    "Open Pomodoros are plans and never count.".to_string()
                ],
                parameters: Some(MetricParameters {
                    measure: Some("minutes".to_string()),
                    themes: Vec::new(),
                    exclude_themes: Vec::new(),
                    event: None,
                    tags_any: Vec::new(),
                    tags_all: Vec::new(),
                    in_notes: Vec::new(),
                    exclude_in: Vec::new(),
                    task_kind: None,
                    recurring: None,
                    tags: Vec::new(),
                    match_text: None,
                    field: None,
                    field_source: None,
                    expr: None,
                    dependencies: Vec::new(),
                    select: None,
                    tiers: None,
                    clock: None,
                    collected_from: None,
                }),
                summary: MetricSummary {
                    headline: Headline {
                        value: Some(290),
                        display: "4h 50m".to_string(),
                        suffix: Some("/day".to_string()),
                        stat: Some("median".to_string()),
                    },
                    total: Some(ValueDisplay {
                        value: Some(8120),
                        display: "135h 20m".to_string(),
                    }),
                    mean: Some(290),
                    p25: Some(220),
                    p75: Some(330),
                    days_with_data: 28,
                    days_met: None,
                    prior: Some(PriorHeadline {
                        headline: Headline {
                            value: Some(274),
                            display: "4h 34m".to_string(),
                            suffix: None,
                            stat: None,
                        },
                    }),
                    delta: Some(Delta {
                        display: "▲ 6%".to_string(),
                        words: "up 6% vs the prior 4 weeks".to_string(),
                        sign: 1,
                    }),
                    total_clock_breakdown: None,
                },
                chart: ChartBand {
                    group: GroupName::Day,
                    p25: Some(220),
                    p75: Some(330),
                },
                points: vec![
                    SeriesPoint {
                        date: date(2026, 9, 14),
                        end: date(2026, 9, 14),
                        value: None,
                        display: "–".to_string(),
                        quality: DataQuality::Missing,
                        reason: Some("no daily note".to_string()),
                        provisional: false,
                        pending: false,
                        tally: None,
                        rolling_median: Some(255),
                        typical: None,
                        num: None,
                        den: None,
                        partial: None,
                        parts: BTreeMap::new(),
                        parts_display: BTreeMap::new(),
                        apportioned: BTreeMap::new(),
                        checklist_state: None,
                        off_clock: None,
                        clock_breakdown: None,
                        parts_clock_breakdown: Default::default(),
                    },
                    SeriesPoint {
                        date: date(2026, 10, 11),
                        end: date(2026, 10, 11),
                        value: Some(25),
                        display: "25m".to_string(),
                        quality: DataQuality::Ok,
                        reason: None,
                        provisional: true,
                        pending: false,
                        tally: None,
                        rolling_median: None,
                        typical: None,
                        num: None,
                        den: None,
                        partial: None,
                        parts,
                        parts_display: BTreeMap::from([(
                            "theme".to_string(),
                            BTreeMap::from([(
                                "GTD".to_string(),
                                "25m".to_string(),
                            )]),
                        )]),
                        apportioned: BTreeMap::new(),
                        checklist_state: None,
                        off_clock: None,
                        clock_breakdown: None,
                        parts_clock_breakdown: Default::default(),
                    },
                ],
                prior_points: Vec::new(),
                daily_points: Vec::new(),
                parts_summary,
                chores: Vec::new(),
                warnings: Vec::new(),
            }],
            health: HealthReport {
                journal: JournalHealthReport {
                    since: Some(date(2026, 10, 12)),
                    malformed_lines: 0,
                    hosts: vec![JournalHostReport {
                        host: "apollo".to_string(),
                        events: 41,
                        last_ts: "2026-10-11T05:41:07-04:00".to_string(),
                        last_day: date(2026, 10, 11),
                    }],
                },
                tasks: TaskHealthReport {
                    invalid_dates: 3,
                    closed_without_date: 220,
                    missing_created: None,
                },
                homes: HomesHealthReport::default(),
            },
            warnings: vec![StatsWarning {
                code: "journal_gap".to_string(),
                metric: Some("reviewed".to_string()),
                date: Some(date(2026, 10, 9)),
                message: "Review closed but no answers were recorded"
                    .to_string(),
            }],
            homes: BTreeMap::new(),
            theme_hues: BTreeMap::new(),
            sessions: Vec::new(),
            gap_time: GapTimeReport::empty(),
            day_spans: Vec::new(),
            day_spans_truncated: false,
        };

        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["today"], "2026-10-11");
        assert_eq!(json["range"]["preset"], "4w");
        assert_eq!(json["range"]["start"], "2026-09-13");
        assert_eq!(json["range"]["end"], "2026-10-10");
        assert_eq!(json["metrics"][0]["origin"], "builtin");
        assert_eq!(json["metrics"][0]["parameters"]["measure"], "minutes");
        assert_eq!(
            json["metrics"][0]["points"][0]["value"],
            serde_json::Value::Null
        );
        assert!(json["metrics"][0]["points"][0].get("parts").is_none());
        assert_eq!(json["metrics"][0]["points"][0]["reason"], "no daily note");
        assert_eq!(
            json["metrics"][0]["points"][1]["parts"]["theme"]["GTD"],
            25
        );
        assert_eq!(
            json["metrics"][0]["points"][1]["rolling_median"],
            serde_json::Value::Null
        );
        assert!(json["metrics"][0]["points"][0].get("partial").is_none());
        assert_eq!(json["metrics"][0]["chart"]["group"], "day");
        assert_eq!(json["metrics"][0]["chart"]["p25"], 220);
        assert_eq!(json["metrics"][0]["chart"]["p75"], 330);
        assert!(json["metrics"][0].get("daily_points").is_none());
        assert!(json["metrics"][0].get("chores").is_none());
        assert_eq!(
            json["metrics"][0]["points"][1]["parts_display"]["theme"]["GTD"],
            "25m"
        );
        assert!(json["metrics"][0]["points"][0]
            .get("checklist_state")
            .is_none());
        assert_eq!(json["health"]["tasks"]["invalid_dates"], 3);
        assert!(json["health"]["tasks"].get("missing_created").is_none());
        assert_eq!(json["warnings"][0]["date"], "2026-10-09");
    }

    #[test]
    fn ratio_and_grouped_fields_are_optional() {
        let point = SeriesPoint {
            date: date(2026, 10, 1),
            end: date(2026, 10, 7),
            value: Some(1000),
            display: "10%".to_string(),
            quality: DataQuality::Ok,
            reason: None,
            provisional: false,
            pending: false,
            tally: None,
            rolling_median: Some(1000),
            typical: None,
            num: Some(1),
            den: Some(10),
            partial: Some(true),
            parts: BTreeMap::new(),
            parts_display: BTreeMap::new(),
            apportioned: BTreeMap::new(),
            checklist_state: None,
            off_clock: None,
            clock_breakdown: None,
            parts_clock_breakdown: Default::default(),
        };
        let json = serde_json::to_value(&point).unwrap();
        assert_eq!(json["num"], 1);
        assert_eq!(json["den"], 10);
        assert_eq!(json["partial"], true);
        assert_eq!(json["date"], "2026-10-01");
        assert_eq!(json["end"], "2026-10-07");
        let _ = [GroupName::Week, GroupName::Month, GroupName::Quarter];
    }
}
