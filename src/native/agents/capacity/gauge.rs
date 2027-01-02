//! Percent, fill, and color-step rules for a share of agent capacity in use.
//!
//! These copy Bob Mac Capture, so a number Bob reports reads the same as the
//! capture panel's chip: the whole percent is `MachineFleetLoad.swift` and the
//! step is `MachineCapacityInk.swift`. Change them together. The fixture
//! `tests/fixtures/capacity/percent-gauge.json` records the expected results
//! and colors for clients that draw the chip.
//!
//! `used` and `limit` share any unit: slots, unit-seconds, or a percent over
//! `100.0`.

use serde::{Serialize, Serializer};

/// The color of the chip: how much is free in ten steps, or none of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// `0` is nearly full and red, `9` is nearly all free and blue.
    Free(u8),
    /// Full or over the limit: the number stands on solid red.
    Full,
}

impl Serialize for Step {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match self {
            Self::Free(step) => serializer.serialize_u8(*step),
            Self::Full => serializer.serialize_str("full"),
        }
    }
}

/// What a chip draws besides its number.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Gauge {
    /// The filled share in `0..=1`: exactly `0` or `1` when the load shows as
    /// zero or full. Over the limit stays at `1`.
    pub(crate) fill: f64,
    pub(crate) step: Step,
}

/// Whole percent in use, or `None` when there is no usable limit.
///
/// Only a load shown as zero is `0` and only one shown as full is `100`, so
/// the percent never contradicts `used` and `limit` at two decimal places.
/// Over the limit is at least `100`.
pub(crate) fn whole_percent(used: f64, limit: f64) -> Option<u64> {
    let (shown_used, shown_limit) = shown(used, limit)?;
    let percent = 100.0 * (used / limit);
    if !percent.is_finite() {
        return None;
    }
    let whole = if shown_used == 0.0 {
        0.0
    } else if shown_used == shown_limit {
        100.0
    } else if shown_used < shown_limit {
        percent.round().clamp(1.0, 99.0)
    } else {
        percent.round().max(100.0)
    };
    // `as` saturates on a huge value.
    Some(whole as u64)
}

/// Whole percent free, `0..=100`, or `None` when there is no usable limit. It
/// rounds as [`whole_percent`] does, so only a full machine shows `0` and only
/// an idle one shows `100`.
pub(crate) fn free_percent(free: f64, limit: f64) -> Option<u64> {
    whole_percent(free.max(0.0).min(limit), limit)
}

/// The chip's fill and step, or `None` when there is no usable limit.
pub(crate) fn gauge(used: f64, limit: f64) -> Option<Gauge> {
    let (shown_used, shown_limit) = shown(used, limit)?;
    if shown_used >= shown_limit {
        return Some(Gauge {
            fill: 1.0,
            step: Step::Full,
        });
    }
    let free = (limit - used.max(0.0)).max(0.0);
    let percent = rounded(free / limit * 100.0, 6);
    // `as` truncates toward zero, and integer division does too, as in Swift.
    let step = ((percent.floor() as i64 - 1) / 10).clamp(0, 9) as u8;
    let fill = if shown_used == 0.0 {
        0.0
    } else {
        (used / limit).clamp(0.0, 1.0)
    };
    Some(Gauge {
        fill,
        step: Step::Free(step),
    })
}

/// The text of a percent: `66%`, or `–` when there is none. It never shows a
/// missing value as zero.
pub(crate) fn display(percent: Option<u64>) -> String {
    match percent {
        Some(percent) => format!("{percent}%"),
        None => "\u{2013}".to_owned(),
    }
}

/// `used` and `limit` at two decimal places, when they make a load at all.
fn shown(used: f64, limit: f64) -> Option<(f64, f64)> {
    if !used.is_finite() || !limit.is_finite() {
        return None;
    }
    let shown_limit = rounded(limit, 2);
    (shown_limit > 0.0).then(|| (rounded(used, 2), shown_limit))
}

/// Round the exact binary value, as Python's `round` does. Multiplying first
/// would turn 11.995, which is stored slightly lower, into 12.
fn rounded(value: f64, places: usize) -> f64 {
    format!("{value:.places$}").parse().unwrap_or(value)
}
