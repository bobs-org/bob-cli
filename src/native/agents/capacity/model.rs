//! Contract A (gateway input) and Contract B (`bob agents capacity -f json`)
//! models plus pure projection logic.
//!
//! SASE decides what capacity means; bob owns every word, tone, glance glyph,
//! gauge fill, and stale fallback that clients render.

use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize, Serializer};

use super::{
    gauge::free_percent,
    pick::{MachinePick, NOT_AUTOMATIC},
};
use crate::native::{config::AgentMachine, pomodoro_homes::Hue};

/// Schema version for both Contract A (gateway) and Contract B (bob JSON).
pub(crate) const CAPACITY_SCHEMA_VERSION: u32 = 1;

/// Readings at or past this age switch to their `stale` projection.
pub(crate) const STALE_AFTER_SECS: i64 = 180;

/// Small tolerance for floating-point free/over comparisons.
const FLOAT_EPS: f64 = 1e-6;

/// Upper bound on gateway-reported `age_seconds` so timestamp arithmetic never
/// overflows.
const MAX_AGE_SECONDS: f64 = 365.0 * 24.0 * 3600.0 * 100.0;

/// Warning item shared between Contract A and Contract B.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CapacityWarning {
    pub(crate) code: String,
    pub(crate) message: String,
}

/// Verdict state reported by SASE in Contract A.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GatewayState {
    Ok,
    Tight,
    Full,
    Over,
    Blocked,
    Unknown,
}

impl GatewayState {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ok" => Some(Self::Ok),
            "tight" => Some(Self::Tight),
            "full" => Some(Self::Full),
            "over" => Some(Self::Over),
            "blocked" => Some(Self::Blocked),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// Validated Contract A response from `GET /api/v1/capacity`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GatewayReading {
    pub(crate) state: GatewayState,
    pub(crate) age_seconds: f64,
    pub(crate) used: Option<f64>,
    pub(crate) limit: Option<f64>,
    pub(crate) free: Option<f64>,
    pub(crate) room: Option<u64>,
    pub(crate) queued: Option<u64>,
    pub(crate) warnings: Vec<CapacityWarning>,
}

#[derive(Debug, Deserialize)]
struct RawGatewayCapacity {
    schema_version: u32,
    age_seconds: f64,
    state: String,
    #[serde(default)]
    used: Option<f64>,
    #[serde(default)]
    limit: Option<f64>,
    #[serde(default)]
    free: Option<f64>,
    #[serde(default)]
    room: Option<u64>,
    #[serde(default)]
    queued: Option<u64>,
    #[serde(default)]
    warnings: Option<Vec<CapacityWarning>>,
}

/// Parse and validate a Contract A JSON body. Returns `None` for malformed
/// JSON, unknown schema versions, invalid states, or missing required counts.
pub(crate) fn parse_contract_a(bytes: &[u8]) -> Option<GatewayReading> {
    let raw: RawGatewayCapacity = serde_json::from_slice(bytes).ok()?;
    if raw.schema_version != CAPACITY_SCHEMA_VERSION {
        return None;
    }
    if !raw.age_seconds.is_finite() {
        return None;
    }
    let state = GatewayState::parse(&raw.state)?;
    if raw
        .used
        .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        return None;
    }
    if raw
        .limit
        .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        return None;
    }
    if raw.free.is_some_and(|value| !value.is_finite()) {
        return None;
    }
    let (used, limit, free, room, queued) = match state {
        GatewayState::Ok
        | GatewayState::Tight
        | GatewayState::Full
        | GatewayState::Over => {
            let used = raw.used?;
            let limit = raw.limit?;
            let free = raw.free?;
            let room = raw.room?;
            let queued = raw.queued.unwrap_or(0);
            (
                Some(used),
                Some(limit),
                Some(free),
                Some(room),
                Some(queued),
            )
        }
        GatewayState::Blocked | GatewayState::Unknown => {
            (raw.used, raw.limit, None, None, raw.queued)
        }
    };
    Some(GatewayReading {
        state,
        age_seconds: raw.age_seconds.clamp(0.0, MAX_AGE_SECONDS),
        used,
        limit,
        free,
        room,
        queued,
        warnings: raw.warnings.unwrap_or_default(),
    })
}

/// A non-`unknown` verdict state stored in the local cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GoodState {
    Ok,
    Tight,
    Full,
    Over,
    Blocked,
}

/// The last trusted reading for one machine, stored in `capacity.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct GoodReading {
    pub(crate) as_of: String,
    pub(crate) state: GoodState,
    pub(crate) used: Option<f64>,
    pub(crate) limit: Option<f64>,
    pub(crate) free: Option<f64>,
    pub(crate) room: Option<u64>,
    pub(crate) queued: Option<u64>,
    #[serde(default)]
    pub(crate) warnings: Vec<CapacityWarning>,
}

impl GoodReading {
    /// Convert a validated Contract A reading into a cacheable `GoodReading`
    /// anchored to `now`. Returns `None` when SASE reported `unknown`.
    pub(crate) fn from_gateway(
        reading: GatewayReading,
        now: DateTime<Utc>,
    ) -> Option<Self> {
        let state = match reading.state {
            GatewayState::Ok => GoodState::Ok,
            GatewayState::Tight => GoodState::Tight,
            GatewayState::Full => GoodState::Full,
            GatewayState::Over => GoodState::Over,
            GatewayState::Blocked => GoodState::Blocked,
            GatewayState::Unknown => return None,
        };
        let now_sec = truncate_to_second(now);
        let age_secs = reading.age_seconds.floor() as i64;
        let as_of = now_sec - Duration::seconds(age_secs);
        Some(Self {
            as_of: fmt_utc_sec(as_of),
            state,
            used: reading.used,
            limit: reading.limit,
            free: reading.free,
            room: reading.room,
            queued: reading.queued,
            warnings: reading.warnings,
        })
    }
}

/// Why a machine could not provide a live reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FailureReason {
    NoGatewayUrl,
    InvalidGatewayUrl,
    Http401,
    Http404,
    Http503,
    SaseUnknown,
    Unreachable,
}

impl FailureReason {
    /// Actionable note shown when the row renders in the `unknown` tone.
    pub(crate) fn note(self, machine_name: &str) -> Option<String> {
        match self {
            Self::NoGatewayUrl => Some(format!(
                "No gateway_url for {machine_name} in agents.machines"
            )),
            Self::InvalidGatewayUrl => Some(format!(
                "Invalid gateway_url for {machine_name} in agents.machines"
            )),
            Self::Http401 => {
                Some(format!("{machine_name} does not accept this login"))
            }
            Self::Http404 => Some(format!("Update SASE on {machine_name}")),
            Self::Http503 => Some(format!(
                "SASE's scheduler on {machine_name} is not reporting"
            )),
            Self::SaseUnknown | Self::Unreachable => None,
        }
    }
}

/// Freshness state of a row in Contract B.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MachineStatus {
    Live,
    Stale,
    Unavailable,
}

/// Visual tone for all clients (menu bar, Obsidian footer, machine menus, CLI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tone {
    Room,
    None,
    Blocked,
    Unknown,
}

/// Precomputed stale appearance clients switch to at `stale_at`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct StaleProjection {
    pub(crate) tone: Tone,
    pub(crate) glance: String,
    pub(crate) fill: Option<f64>,
    pub(crate) headline: String,
    pub(crate) detail: Option<String>,
    /// An exclusion outlives the reading. A failed check does not: without a
    /// number there is nothing for it to explain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) auto_note: Option<&'static str>,
}

/// One machine row in Contract B (`bob agents capacity -f json`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MachineCapacityRow {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) hue: Hue,
    pub(crate) status: MachineStatus,
    pub(crate) tone: Tone,
    pub(crate) glance: String,
    pub(crate) fill: Option<f64>,
    pub(crate) headline: String,
    pub(crate) detail: Option<String>,
    pub(crate) note: Option<String>,
    /// The whole percent free, for any live reading with a usable limit.
    pub(crate) free_percent: Option<u64>,
    /// Why `%sase:auto` skips a machine whose number looks usable. Absent when
    /// it does not, and with capacity pacing off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) auto_note: Option<&'static str>,
    #[serde(serialize_with = "serialize_opt_clean_f64")]
    pub(crate) used: Option<f64>,
    #[serde(serialize_with = "serialize_opt_clean_f64")]
    pub(crate) limit: Option<f64>,
    #[serde(serialize_with = "serialize_opt_clean_f64")]
    pub(crate) free: Option<f64>,
    pub(crate) room: Option<u64>,
    pub(crate) queued: Option<u64>,
    pub(crate) warnings: Vec<CapacityWarning>,
    pub(crate) as_of: Option<String>,
    pub(crate) stale_at: Option<String>,
    pub(crate) stale: StaleProjection,
}

impl MachineCapacityRow {
    /// Say why automatic picks skip this machine. Only for capacity pacing on.
    pub(crate) fn note_auto(
        &mut self,
        machine: &AgentMachine,
        last_error: Option<FailureReason>,
    ) {
        if !machine.capacity_pacing {
            self.auto_note = Some(NOT_AUTOMATIC);
            self.stale.auto_note = Some(NOT_AUTOMATIC);
        } else if last_error.is_some()
            && self.status == MachineStatus::Live
            && self.tone != Tone::Blocked
        {
            self.auto_note = Some("last check failed");
        }
    }
}

/// Top-level Contract B document (`bob agents capacity -f json`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CapacityReport<'a> {
    pub(crate) ok: bool,
    pub(crate) schema_version: u32,
    pub(crate) now: String,
    pub(crate) machines: Vec<MachineCapacityRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) auto: Option<MachinePick<'a>>,
}

/// Project one configured machine into its Contract B row.
pub(crate) fn project_machine(
    machine: &AgentMachine,
    last_good: Option<&GoodReading>,
    last_error: Option<FailureReason>,
    now: DateTime<Utc>,
) -> MachineCapacityRow {
    let now_sec = truncate_to_second(now);
    let parsed_good = last_good.and_then(|good| {
        parse_utc(&good.as_of).map(|as_of| (good, truncate_to_second(as_of)))
    });

    let Some((good, as_of_dt)) = parsed_good else {
        let stale = stale_projection_none();
        return MachineCapacityRow {
            name: machine.name.clone(),
            label: machine.label.clone(),
            hue: machine.color,
            status: MachineStatus::Unavailable,
            tone: Tone::Unknown,
            glance: stale.glance.clone(),
            fill: None,
            headline: stale.headline.clone(),
            detail: None,
            note: last_error.and_then(|reason| reason.note(&machine.name)),
            free_percent: None,
            auto_note: None,
            used: None,
            limit: None,
            free: None,
            room: None,
            queued: None,
            warnings: Vec::new(),
            as_of: None,
            stale_at: None,
            stale,
        };
    };

    let stale_at_dt = as_of_dt + Duration::seconds(STALE_AFTER_SECS);
    let as_of = Some(fmt_utc_sec(as_of_dt));
    let stale_at = Some(fmt_utc_sec(stale_at_dt));
    let stale = stale_projection_from_good(good);

    // A reading is live only when `as_of <= now < stale_at`. If the host clock
    // jumped backward past `as_of`, we cannot trust how old the reading really
    // is, so it falls back to the stale/unknown form.
    if now_sec < as_of_dt || now_sec >= stale_at_dt {
        return MachineCapacityRow {
            name: machine.name.clone(),
            label: machine.label.clone(),
            hue: machine.color,
            status: MachineStatus::Stale,
            tone: stale.tone,
            glance: stale.glance.clone(),
            fill: stale.fill,
            headline: stale.headline.clone(),
            detail: stale.detail.clone(),
            note: last_error.and_then(|reason| reason.note(&machine.name)),
            free_percent: None,
            auto_note: None,
            used: None,
            limit: None,
            free: None,
            room: None,
            queued: None,
            warnings: Vec::new(),
            as_of,
            stale_at,
            stale,
        };
    }

    if good.state == GoodState::Blocked {
        let detail = good
            .queued
            .filter(|&queued| queued > 0)
            .map(|queued| format!("{queued} queued"));
        return MachineCapacityRow {
            name: machine.name.clone(),
            label: machine.label.clone(),
            hue: machine.color,
            status: MachineStatus::Live,
            tone: Tone::Blocked,
            glance: "!".to_owned(),
            fill: None,
            headline: "blocked".to_owned(),
            detail,
            note: Some("New agents are blocked".to_owned()),
            free_percent: None,
            auto_note: None,
            used: good.used,
            limit: good.limit,
            free: None,
            room: None,
            queued: good.queued,
            warnings: good.warnings.clone(),
            as_of,
            stale_at,
            stale,
        };
    }

    let used = good.used.unwrap_or(0.0);
    let limit = good.limit.unwrap_or(0.0);
    let free = good.free.unwrap_or(0.0);
    let queued = good.queued.unwrap_or(0);
    let is_over = good.state == GoodState::Over || free < -FLOAT_EPS;
    let room = if is_over { 0 } else { good.room.unwrap_or(0) };
    let detail = Some(format_in_use(used, limit, queued));

    let (tone, glance, fill, headline, note) = if is_over {
        let over = (-free).max(used - limit).max(0.0);
        (
            Tone::None,
            "0".to_owned(),
            Some(0.0),
            "0 free".to_owned(),
            Some(format!("Over by {}", format_units(over))),
        )
    } else if room >= 1 {
        (
            Tone::Room,
            room.to_string(),
            Some(compute_fill(free, limit)),
            format!("{room} free"),
            None,
        )
    } else if free > FLOAT_EPS {
        (
            Tone::None,
            "0".to_owned(),
            Some(compute_fill(free, limit)),
            "0 free".to_owned(),
            Some(format!(
                "{} unit free, so a default agent would queue",
                format_units(free)
            )),
        )
    } else {
        (
            Tone::None,
            "0".to_owned(),
            Some(0.0),
            "0 free".to_owned(),
            None,
        )
    };

    MachineCapacityRow {
        name: machine.name.clone(),
        label: machine.label.clone(),
        hue: machine.color,
        status: MachineStatus::Live,
        tone,
        glance,
        fill,
        headline,
        detail,
        note,
        free_percent: free_percent(if is_over { 0.0 } else { free }, limit),
        auto_note: None,
        used: Some(used),
        limit: Some(limit),
        free: Some(free),
        room: Some(room),
        queued: Some(queued),
        warnings: good.warnings.clone(),
        as_of,
        stale_at,
        stale,
    }
}

fn stale_projection_none() -> StaleProjection {
    StaleProjection {
        tone: Tone::Unknown,
        glance: "\u{2013}".to_owned(),
        fill: None,
        headline: "no answer".to_owned(),
        detail: None,
        auto_note: None,
    }
}

fn stale_projection_from_good(good: &GoodReading) -> StaleProjection {
    let detail = if good.state == GoodState::Blocked {
        Some("Last seen blocked".to_owned())
    } else if let (Some(used), Some(limit)) = (good.used, good.limit) {
        Some(format!(
            "Last seen {} of {} in use",
            format_units(used),
            format_units(limit)
        ))
    } else {
        None
    };
    StaleProjection {
        tone: Tone::Unknown,
        glance: "\u{2013}".to_owned(),
        fill: None,
        headline: "no answer".to_owned(),
        detail,
        auto_note: None,
    }
}

/// `free / limit` clamped to `0..=1` and rounded to 2 decimal places. A tiny
/// positive free sliver stays at `0.01` so gauges still hint at partial space.
pub(crate) fn compute_fill(free: f64, limit: f64) -> f64 {
    if limit <= 0.0 || !free.is_finite() || !limit.is_finite() {
        return 0.0;
    }
    let ratio = (free / limit).clamp(0.0, 1.0);
    let rounded = (ratio * 100.0).round() / 100.0;
    if ratio > FLOAT_EPS && rounded == 0.0 {
        0.01
    } else {
        rounded
    }
}

/// Format a slot count cleanly without trailing decimal zeros (`6.25`, `8`, `0`).
pub(crate) fn format_units(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let normalized = if rounded.abs() < 0.005 { 0.0 } else { rounded };
    let text = format!("{normalized:.2}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_owned()
}

fn format_in_use(used: f64, limit: f64, queued: u64) -> String {
    let base =
        format!("{} of {} in use", format_units(used), format_units(limit));
    if queued > 0 {
        format!("{base} \u{b7} {queued} queued")
    } else {
        base
    }
}

pub(crate) fn truncate_to_second(at: DateTime<Utc>) -> DateTime<Utc> {
    Utc.timestamp_opt(at.timestamp(), 0).single().unwrap_or(at)
}

pub(crate) fn fmt_utc_sec(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(crate) fn parse_utc(stamp: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(stamp.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn serialize_opt_clean_f64<S: Serializer>(
    value: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        None => serializer.serialize_none(),
        Some(raw) => {
            let rounded = raw.round();
            if (raw - rounded).abs() < 1e-9 && rounded.abs() < 1e15 {
                serializer.serialize_i64(rounded as i64)
            } else {
                serializer.serialize_f64(*raw)
            }
        }
    }
}
