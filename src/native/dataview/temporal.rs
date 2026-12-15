//! Dataview 0.5.68 date and duration semantics for native queries.
//!
//! Dataview holds every date as a Luxon `DateTime` and every duration as a
//! Luxon `Duration`. The native engine keeps source text instead
//! ([`DataviewValue::Date`], [`DataviewValue::DateTime`],
//! [`DataviewValue::Duration`]), so this module re-reads that text whenever
//! a query needs the value itself: chronological comparison, member access
//! (`.hour`, `.minutes`), and the date/duration operator table.
//!
//! Arithmetic ports Luxon 3.4.3 (`diff`, `plus`, `shiftTo`, `normalize`,
//! `toISO`), the version Dataview 0.5.68 bundles, so a computed duration
//! prints the ISO text the Obsidian engine returns (`PT27M`, `P1W3D`). A
//! value without an explicit offset is a Bob-local wall-clock reading (the
//! configured `timezone`, else the host zone), as Luxon's local zone is in
//! Obsidian.

use super::*;
use chrono::{
    DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime,
    NaiveTime, Offset, TimeZone, Timelike,
};
use chrono_tz::Tz;
use regex::Regex;
use std::{cmp::Ordering, sync::OnceLock};

/// A Dataview date: a wall-clock reading plus the zone it is read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DataviewInstant {
    local: NaiveDateTime,
    zone: Zone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// Bob-local time, like Luxon's local zone in Obsidian.
    Local,
    /// An explicit offset east of UTC in seconds (`Z`, `+05:30`).
    Fixed(i32),
}

/// The zone that resolves [`Zone::Local`] readings to instants.
#[derive(Debug, Clone, Copy)]
enum LocalZone {
    Configured(Tz),
    Host,
}

impl LocalZone {
    fn current() -> Self {
        crate::native::env::configured_timezone()
            .map_or(Self::Host, Self::Configured)
    }

    /// Reads Bob's zone only when one of `instants` needs it.
    fn for_instants(instants: &[DataviewInstant]) -> Self {
        if instants.iter().any(|instant| instant.zone == Zone::Local) {
            Self::current()
        } else {
            Self::Host
        }
    }

    /// Seconds east of UTC at the epoch millisecond `epoch`.
    fn offset_at(self, epoch: i64) -> i32 {
        let Some(utc) = DateTime::from_timestamp_millis(epoch) else {
            return 0;
        };
        let utc = utc.naive_utc();
        match self {
            Self::Configured(timezone) => timezone
                .offset_from_utc_datetime(&utc)
                .fix()
                .local_minus_utc(),
            Self::Host => {
                Local.offset_from_utc_datetime(&utc).local_minus_utc()
            }
        }
    }
}

impl Zone {
    fn offset_at(self, epoch: i64, local_zone: LocalZone) -> i32 {
        match self {
            Self::Fixed(offset) => offset,
            Self::Local => local_zone.offset_at(epoch),
        }
    }
}

fn offset_millis(seconds: i32) -> i64 {
    i64::from(seconds) * 1000
}

/// Luxon's `fixOffset`: the epoch whose reading in `zone` is `local_millis`,
/// starting from the offset guess `guess`. A reading skipped by a DST jump
/// resolves with the earlier offset, so it lands after the jump.
fn fix_offset(
    local_millis: i64,
    guess: i32,
    zone: Zone,
    local_zone: LocalZone,
) -> (i64, i32) {
    let mut epoch = local_millis - offset_millis(guess);
    let second_guess = zone.offset_at(epoch, local_zone);
    if second_guess == guess {
        return (epoch, guess);
    }
    epoch -= offset_millis(second_guess - guess);
    let third_guess = zone.offset_at(epoch, local_zone);
    if second_guess == third_guess {
        return (epoch, second_guess);
    }
    (
        local_millis - offset_millis(second_guess.min(third_guess)),
        second_guess.max(third_guess),
    )
}

impl DataviewInstant {
    fn local_millis(self) -> i64 {
        self.local.and_utc().timestamp_millis()
    }

    /// Resolves `local` in this instant's zone, using this instant's offset
    /// as the guess the way Luxon's `set` and `plus` do.
    fn anchor(self, local: NaiveDateTime, local_zone: LocalZone) -> i64 {
        let guess = self.offset(local_zone);
        let local_millis = local.and_utc().timestamp_millis();
        fix_offset(local_millis, guess, self.zone, local_zone).0
    }

    fn offset(self, local_zone: LocalZone) -> i32 {
        let local_millis = self.local_millis();
        let guess = self.zone.offset_at(local_millis, local_zone);
        fix_offset(local_millis, guess, self.zone, local_zone).1
    }

    fn epoch_millis(self, local_zone: LocalZone) -> i64 {
        let local_millis = self.local_millis();
        let guess = self.zone.offset_at(local_millis, local_zone);
        fix_offset(local_millis, guess, self.zone, local_zone).0
    }

    fn from_epoch(
        epoch: i64,
        zone: Zone,
        local_zone: LocalZone,
    ) -> Option<Self> {
        let offset = zone.offset_at(epoch, local_zone);
        let local = DateTime::from_timestamp_millis(
            epoch.checked_add(offset_millis(offset))?,
        )?
        .naive_utc();
        Some(Self { local, zone })
    }
}

/// Reads Dataview's date literal grammar over the whole of `text`:
/// `YYYY-MM-DD[THH[:mm[:ss[.SSS][Z|±H[H][:mm]]]]]`. Returns the instant and
/// whether the text names a time of day. Dataview's bare `YYYY-MM` month
/// form and bracketed IANA zone names stay unread here.
fn parse_dataview_literal(text: &str) -> Option<(DataviewInstant, bool)> {
    let mut scanner = Scanner {
        bytes: text.as_bytes(),
        position: 0,
    };
    let year = scanner.digits(4)?;
    scanner.expect(b'-')?;
    let month = scanner.digits(2)?;
    scanner.expect(b'-')?;
    let day = scanner.digits(2)?;
    let date = NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)?;
    let mut clock = [0u32; 4];
    let mut zone = Zone::Local;
    let has_time = scanner.eat(b'T');
    if has_time {
        clock[0] = scanner.digits(2)?;
        if scanner.eat(b':') {
            clock[1] = scanner.digits(2)?;
            if scanner.eat(b':') {
                clock[2] = scanner.digits(2)?;
                if scanner.eat(b'.') {
                    clock[3] = scanner.digits(3)?;
                }
                zone = scanner.zone()?;
            }
        }
    }
    if scanner.position != scanner.bytes.len() {
        return None;
    }
    let time =
        NaiveTime::from_hms_milli_opt(clock[0], clock[1], clock[2], clock[3])?;
    Some((
        DataviewInstant {
            local: date.and_time(time),
            zone,
        },
        has_time,
    ))
}

struct Scanner<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Scanner<'_> {
    fn digits(&mut self, count: usize) -> Option<u32> {
        let end = self.position.checked_add(count)?;
        let digits = self.bytes.get(self.position..end)?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.position = end;
        Some(
            digits
                .iter()
                .fold(0, |value, digit| value * 10 + u32::from(digit - b'0')),
        )
    }

    fn eat(&mut self, byte: u8) -> bool {
        let matched = self.bytes.get(self.position) == Some(&byte);
        if matched {
            self.position += 1;
        }
        matched
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        self.eat(byte).then_some(())
    }

    /// The optional zone after the seconds: `Z`, `±H`, `±HH`, or either
    /// with `:mm`.
    fn zone(&mut self) -> Option<Zone> {
        if self.eat(b'Z') {
            return Some(Zone::Fixed(0));
        }
        let sign = if self.eat(b'+') {
            1
        } else if self.eat(b'-') {
            -1
        } else {
            return Some(Zone::Local);
        };
        let hours = self.digits(2).or_else(|| self.digits(1))?;
        let minutes = if self.eat(b':') { self.digits(2)? } else { 0 };
        let offset = sign * i32::try_from(hours * 3600 + minutes * 60).ok()?;
        FixedOffset::east_opt(offset)?;
        Some(Zone::Fixed(offset))
    }
}

/// Reads any text the native engine types as a date or datetime.
pub(super) fn parse_date_text(text: &str) -> Option<DataviewInstant> {
    let text = text.trim();
    if let Some((instant, _)) = parse_dataview_literal(text) {
        return Some(instant);
    }
    if let Ok(datetime) = DateTime::parse_from_rfc3339(text) {
        return Some(DataviewInstant {
            local: datetime.naive_local(),
            zone: Zone::Fixed(datetime.offset().local_minus_utc()),
        });
    }
    if let Ok(local) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S")
    {
        return Some(DataviewInstant {
            local,
            zone: Zone::Local,
        });
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    Some(DataviewInstant {
        local: date.and_time(NaiveTime::MIN),
        zone: Zone::Local,
    })
}

/// Whether `text` is a Dataview datetime literal with a time of day, such as
/// a `YYYY-MM-DDTHH:MM` minute companion.
pub(super) fn is_dataview_datetime_literal(text: &str) -> bool {
    parse_dataview_literal(text).is_some_and(|(_, has_time)| has_time)
}

fn date_instant(value: &DataviewValue) -> Option<DataviewInstant> {
    match value {
        DataviewValue::Date(text) | DataviewValue::DateTime(text) => {
            parse_date_text(text)
        }
        _ => None,
    }
}

/// The wall-clock fields `dateformat` prints, plus the epoch for `x`.
pub(super) fn date_text_fields(
    text: &str,
) -> Option<(NaiveDateTime, DataviewInstant)> {
    parse_date_text(text).map(|instant| (instant.local, instant))
}

/// Epoch milliseconds of a parsed date, resolving Bob-local readings.
pub(super) fn instant_epoch_millis(instant: DataviewInstant) -> i64 {
    instant.epoch_millis(LocalZone::for_instants(&[instant]))
}

/// Chronological order of two date values; `None` unless both are dates.
pub(super) fn compare_date_values(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<Ordering> {
    if matches!(left, DataviewValue::Date(_)) && left == right {
        return Some(Ordering::Equal);
    }
    let (left, right) = (date_instant(left)?, date_instant(right)?);
    if left.zone == right.zone {
        return Some(left.local.cmp(&right.local));
    }
    let local_zone = LocalZone::for_instants(&[left, right]);
    Some(
        left.epoch_millis(local_zone)
            .cmp(&right.epoch_millis(local_zone)),
    )
}

/// Order of two durations by length; `None` unless both are durations.
pub(super) fn compare_duration_values(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<Ordering> {
    let left = LuxonDuration::from_value(left)?.to_millis();
    let right = LuxonDuration::from_value(right)?.to_millis();
    left.partial_cmp(&right)
}

/// Dataview's date member access (`date.hour`); unknown fields are null.
pub(super) fn date_member(value: &DataviewValue, field: &str) -> DataviewValue {
    let Some(instant) = date_instant(value) else {
        return DataviewValue::Null;
    };
    let local = instant.local;
    let member = match field {
        "year" => i64::from(local.year()),
        "month" => i64::from(local.month()),
        // Dataview maps `weekyear` to Luxon's ISO week number.
        "weekyear" => i64::from(local.iso_week().week()),
        // Dataview's week of the month: `floor(day / 7) + 1`.
        "week" => i64::from(local.day() / 7 + 1),
        "weekday" => i64::from(local.weekday().number_from_monday()),
        "day" => i64::from(local.day()),
        "hour" => i64::from(local.hour()),
        "minute" => i64::from(local.minute()),
        "second" => i64::from(local.second()),
        "millisecond" => i64::from(local.nanosecond() / 1_000_000),
        _ => return DataviewValue::Null,
    };
    DataviewValue::Number(member.into())
}

/// Dataview's duration member access (`dur.minutes`): the whole duration
/// in that unit, possibly fractional; unknown fields are null.
pub(super) fn duration_member(
    value: &DataviewValue,
    field: &str,
) -> DataviewValue {
    let unit = match field {
        "year" | "years" => Unit::Years,
        "month" | "months" => Unit::Months,
        "weeks" => Unit::Weeks,
        "day" | "days" => Unit::Days,
        "hour" | "hours" => Unit::Hours,
        "minute" | "minutes" => Unit::Minutes,
        "second" | "seconds" => Unit::Seconds,
        "millisecond" | "milliseconds" => Unit::Milliseconds,
        _ => return DataviewValue::Null,
    };
    LuxonDuration::from_value(value)
        .map(|duration| number_from_f64_smart(duration.as_unit(unit)))
        .unwrap_or(DataviewValue::Null)
}

fn is_date_value(value: &DataviewValue) -> bool {
    matches!(value, DataviewValue::Date(_) | DataviewValue::DateTime(_))
}

/// Dataview's `date + duration`, `duration + date`, and
/// `duration + duration`; `None` for every other operand pairing.
pub(super) fn temporal_add(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<DataviewValue> {
    match (left, right) {
        (date, DataviewValue::Duration(_)) if is_date_value(date) => {
            Some(shift_date(date, right, false))
        }
        (DataviewValue::Duration(_), date) if is_date_value(date) => {
            Some(shift_date(date, left, false))
        }
        (DataviewValue::Duration(_), DataviewValue::Duration(_)) => {
            Some(combine_durations(left, right, false))
        }
        _ => None,
    }
}

/// Dataview's `date - date` (a duration), `date - duration`, and
/// `duration - duration`; `None` for every other operand pairing.
pub(super) fn temporal_subtract(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<DataviewValue> {
    match (left, right) {
        (left, right) if is_date_value(left) && is_date_value(right) => {
            Some(date_difference(left, right))
        }
        (date, DataviewValue::Duration(_)) if is_date_value(date) => {
            Some(shift_date(date, right, true))
        }
        (DataviewValue::Duration(_), DataviewValue::Duration(_)) => {
            Some(combine_durations(left, right, true))
        }
        _ => None,
    }
}

/// Dataview's `duration * number` and `number * duration`.
pub(super) fn temporal_multiply(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<DataviewValue> {
    match (left, right) {
        (DataviewValue::Duration(_), DataviewValue::Number(factor))
        | (DataviewValue::Number(factor), DataviewValue::Duration(_)) => {
            let duration = if matches!(left, DataviewValue::Duration(_)) {
                left
            } else {
                right
            };
            let factor = factor.as_f64().unwrap_or(f64::NAN);
            Some(scale_duration(duration, |value| value * factor))
        }
        _ => None,
    }
}

/// Dataview's `duration / number`.
pub(super) fn temporal_divide(
    left: &DataviewValue,
    right: &DataviewValue,
) -> Option<DataviewValue> {
    match (left, right) {
        (DataviewValue::Duration(_), DataviewValue::Number(divisor)) => {
            let divisor = divisor.as_f64().unwrap_or(f64::NAN);
            Some(scale_duration(left, |value| value / divisor))
        }
        _ => None,
    }
}

fn date_difference(
    left: &DataviewValue,
    right: &DataviewValue,
) -> DataviewValue {
    let (Some(left), Some(right)) = (date_instant(left), date_instant(right))
    else {
        return DataviewValue::Null;
    };
    let local_zone = LocalZone::for_instants(&[left, right]);
    diff(left, right, local_zone)
        .map(|duration| duration_value(normalize_duration(duration)))
        .unwrap_or(DataviewValue::Null)
}

fn shift_date(
    date: &DataviewValue,
    duration: &DataviewValue,
    subtract: bool,
) -> DataviewValue {
    let (Some(instant), Some(duration)) =
        (date_instant(date), LuxonDuration::from_value(duration))
    else {
        return DataviewValue::Null;
    };
    let duration = if subtract {
        duration.negate()
    } else {
        duration
    };
    let local_zone = LocalZone::for_instants(&[instant]);
    plus(instant, &duration, local_zone)
        .map(|shifted| {
            format_instant(shifted, matches!(date, DataviewValue::Date(_)))
        })
        .unwrap_or(DataviewValue::Null)
}

fn combine_durations(
    left: &DataviewValue,
    right: &DataviewValue,
    subtract: bool,
) -> DataviewValue {
    let (Some(left), Some(right)) = (
        LuxonDuration::from_value(left),
        LuxonDuration::from_value(right),
    ) else {
        return DataviewValue::Null;
    };
    let right = if subtract { right.negate() } else { right };
    duration_value(normalize_duration(left.plus(right)))
}

fn scale_duration(
    duration: &DataviewValue,
    scale: impl Fn(f64) -> f64,
) -> DataviewValue {
    LuxonDuration::from_value(duration)
        .map(|duration| {
            duration_value(normalize_duration(duration.map_units(scale)))
        })
        .unwrap_or(DataviewValue::Null)
}

fn duration_value(duration: LuxonDuration) -> DataviewValue {
    duration
        .to_iso()
        .map(DataviewValue::Duration)
        .unwrap_or(DataviewValue::Null)
}

/// Prints a computed date. A shifted plain date that is still a local
/// midnight stays a date; anything else prints seconds, milliseconds when
/// present, and the explicit offset it carried.
fn format_instant(instant: DataviewInstant, from_date: bool) -> DataviewValue {
    let local = instant.local;
    if from_date
        && instant.zone == Zone::Local
        && local.time() == NaiveTime::MIN
    {
        return DataviewValue::Date(local.format("%Y-%m-%d").to_string());
    }
    let mut text = local.format("%Y-%m-%dT%H:%M:%S").to_string();
    let millis = local.nanosecond() / 1_000_000;
    if millis != 0 {
        text.push_str(&format!(".{millis:03}"));
    }
    match instant.zone {
        Zone::Local => {}
        Zone::Fixed(0) => text.push('Z'),
        Zone::Fixed(offset) => {
            let sign = if offset < 0 { '-' } else { '+' };
            let offset = offset.unsigned_abs();
            text.push_str(&format!(
                "{sign}{:02}:{:02}",
                offset / 3600,
                offset % 3600 / 60
            ));
        }
    }
    DataviewValue::DateTime(text)
}

/// Adds whole calendar years, months, and days to a wall-clock reading the
/// way Luxon's `adjustTime` does: the day of month clamps to the target
/// month before the days move.
fn add_calendar(
    local: NaiveDateTime,
    years: i64,
    months: i64,
    days: i64,
) -> Option<NaiveDateTime> {
    let month_index = i64::from(local.year())
        .checked_mul(12)?
        .checked_add(i64::from(local.month0()))?
        .checked_add(years.checked_mul(12)?)?
        .checked_add(months)?;
    let year = i32::try_from(month_index.div_euclid(12)).ok()?;
    let month = u32::try_from(month_index.rem_euclid(12)).ok()? + 1;
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let next_first = first.checked_add_months(chrono::Months::new(1))?;
    let days_in_month = u32::try_from((next_first - first).num_days()).ok()?;
    let day_offset =
        i64::from(local.day().min(days_in_month) - 1).checked_add(days)?;
    let date =
        first.checked_add_signed(chrono::Duration::try_days(day_offset)?)?;
    Some(date.and_time(local.time()))
}

fn whole_units(value: f64) -> Option<i64> {
    let whole = value.trunc();
    (whole.is_finite() && whole.abs() < 1e12).then_some(whole as i64)
}

/// Luxon `DateTime.plus`: whole calendar units move the wall clock, then
/// every remaining unit moves the instant.
fn plus(
    instant: DataviewInstant,
    duration: &LuxonDuration,
    local_zone: LocalZone,
) -> Option<DataviewInstant> {
    let whole = |unit| duration.get(unit).trunc();
    let years = whole_units(duration.get(Unit::Years))?;
    let months =
        whole_units(whole(Unit::Months) + whole(Unit::Quarters) * 3.0)?;
    let days = whole_units(whole(Unit::Days) + whole(Unit::Weeks) * 7.0)?;
    let local = add_calendar(instant.local, years, months, days)?;
    let mut remainder = LuxonDuration::default();
    for unit in [
        Unit::Years,
        Unit::Quarters,
        Unit::Months,
        Unit::Weeks,
        Unit::Days,
    ] {
        remainder.set(unit, duration.get(unit) - whole(unit));
    }
    for unit in [
        Unit::Hours,
        Unit::Minutes,
        Unit::Seconds,
        Unit::Milliseconds,
    ] {
        remainder.set(unit, duration.get(unit));
    }
    let millis_to_add = remainder.as_unit(Unit::Milliseconds);
    if !millis_to_add.is_finite() {
        return None;
    }
    let epoch = instant
        .anchor(local, local_zone)
        .checked_add(millis_to_add.round() as i64)?;
    DataviewInstant::from_epoch(epoch, instant.zone, local_zone)
}

/// Luxon `left.diff(right, ["years", "months", "days", "hours", "minutes",
/// "seconds", "milliseconds"])`, the units Dataview's date `-` asks for.
fn diff(
    left: DataviewInstant,
    right: DataviewInstant,
    local_zone: LocalZone,
) -> Option<LuxonDuration> {
    let left_epoch = left.epoch_millis(local_zone);
    let right_epoch = right.epoch_millis(local_zone);
    let right_is_later = right_epoch > left_epoch;
    let (earlier, later, later_epoch) = if right_is_later {
        (left, right, right_epoch)
    } else {
        (right, left, left_epoch)
    };
    let earlier_plus = |calendar: [i64; 3]| {
        let local =
            add_calendar(earlier.local, calendar[0], calendar[1], calendar[2])?;
        let epoch = earlier.anchor(local, local_zone);
        DataviewInstant::from_epoch(epoch, earlier.zone, local_zone)
            .map(|instant| (instant, epoch))
    };
    let mut calendar = [0i64; 3];
    let mut cursor = (earlier, earlier.epoch_millis(local_zone));
    for step in 0..calendar.len() {
        let (from, to) = (cursor.0.local, later.local);
        let year_gap = i64::from(to.year()) - i64::from(from.year());
        calendar[step] = match step {
            0 => year_gap,
            1 => {
                i64::from(to.month()) - i64::from(from.month()) + year_gap * 12
            }
            _ => (to.date() - from.date()).num_days(),
        };
        let high_water = earlier_plus(calendar)?;
        if high_water.1 > later_epoch {
            calendar[step] -= 1;
            cursor = earlier_plus(calendar)?;
            if cursor.1 > later_epoch {
                calendar[step] -= 1;
                cursor = earlier_plus(calendar)?;
            }
        } else {
            cursor = high_water;
        }
    }
    let mut calendar_duration = LuxonDuration::default();
    for (unit, value) in [Unit::Years, Unit::Months, Unit::Days]
        .into_iter()
        .zip(calendar)
    {
        calendar_duration.set(unit, value as f64);
    }
    let remaining = (later_epoch - cursor.1) as f64;
    let duration = LuxonDuration::from_millis(remaining)
        .shift_to(&[
            Unit::Hours,
            Unit::Minutes,
            Unit::Seconds,
            Unit::Milliseconds,
        ])
        .plus(calendar_duration);
    Some(if right_is_later {
        duration.negate()
    } else {
        duration
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Years,
    Quarters,
    Months,
    Weeks,
    Days,
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
}

/// Luxon's `orderedUnits`, largest first.
const UNITS: [Unit; 9] = [
    Unit::Years,
    Unit::Quarters,
    Unit::Months,
    Unit::Weeks,
    Unit::Days,
    Unit::Hours,
    Unit::Minutes,
    Unit::Seconds,
    Unit::Milliseconds,
];

const DAY_MILLIS: f64 = 86_400_000.0;

impl Unit {
    fn index(self) -> usize {
        self as usize
    }

    /// Length in Luxon's casual matrix (a 365-day year, a 30-day month).
    fn casual_millis(self) -> f64 {
        match self {
            Self::Years => 365.0 * DAY_MILLIS,
            Self::Quarters => 91.0 * DAY_MILLIS,
            Self::Months => 30.0 * DAY_MILLIS,
            Self::Weeks => 7.0 * DAY_MILLIS,
            Self::Days => DAY_MILLIS,
            Self::Hours => 3_600_000.0,
            Self::Minutes => 60_000.0,
            Self::Seconds => 1_000.0,
            Self::Milliseconds => 1.0,
        }
    }
}

/// Luxon's casual matrix entry: how many `lower` fit in one `higher`.
fn conversion(higher: Unit, lower: Unit) -> f64 {
    match (higher, lower) {
        (Unit::Years, Unit::Quarters) => 4.0,
        (Unit::Years, Unit::Months) => 12.0,
        (Unit::Years, Unit::Weeks) => 52.0,
        (Unit::Quarters, Unit::Months) => 3.0,
        (Unit::Quarters, Unit::Weeks) => 13.0,
        (Unit::Months, Unit::Weeks) => 4.0,
        _ => higher.casual_millis() / lower.casual_millis(),
    }
}

/// A Luxon `Duration` under the casual matrix. Only the units it was built
/// with are defined, as in Luxon's `values` object.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct LuxonDuration {
    values: [Option<f64>; 9],
}

impl LuxonDuration {
    fn from_millis(millis: f64) -> Self {
        let mut duration = Self::default();
        duration.set(Unit::Milliseconds, millis);
        duration
    }

    fn from_value(value: &DataviewValue) -> Option<Self> {
        let DataviewValue::Duration(text) = value else {
            return None;
        };
        Self::from_iso(text.trim()).or_else(|| {
            duration_to_millis(text)
                .map(|millis| Self::from_millis(millis as f64))
        })
    }

    /// Luxon `Duration.fromISO`.
    fn from_iso(text: &str) -> Option<Self> {
        static ISO: OnceLock<Regex> = OnceLock::new();
        let regex = ISO.get_or_init(|| {
            let number = "(-?[0-9]{1,20}(?:\\.[0-9]{1,20})?)";
            Regex::new(&format!(
                "^-?P(?:(?:{number}Y)?(?:{number}M)?(?:{number}W)?\
                 (?:{number}D)?(?:T(?:{number}H)?(?:{number}M)?\
                 (?:(-?[0-9]{{1,20}})(?:[.,](-?[0-9]{{1,20}}))?S)?)?)$"
            ))
            .expect("valid ISO duration regex")
        });
        let captures = regex.captures(text)?;
        let negative = text.starts_with('-');
        let seconds_text = captures.get(7).map(|seconds| seconds.as_str());
        let negate = |value: Option<f64>, force: bool| {
            value.map(|value| {
                if force || (value != 0.0 && negative) {
                    -value
                } else {
                    value
                }
            })
        };
        let floating = |index: usize| {
            captures
                .get(index)
                .and_then(|value| value.as_str().parse::<f64>().ok())
        };
        let mut duration = Self::default();
        for (index, unit) in [
            (1, Unit::Years),
            (2, Unit::Months),
            (3, Unit::Weeks),
            (4, Unit::Days),
            (5, Unit::Hours),
            (6, Unit::Minutes),
        ] {
            duration.values[unit.index()] = negate(floating(index), false);
        }
        duration.values[Unit::Seconds.index()] =
            negate(floating(7), seconds_text == Some("-0"));
        let millis = captures.get(8).and_then(|fraction| {
            format!("0.{}", fraction.as_str())
                .parse::<f64>()
                .ok()
                .map(|fraction| (fraction * 1000.0).floor())
        });
        duration.values[Unit::Milliseconds.index()] = negate(
            millis,
            seconds_text.is_some_and(|seconds| seconds.starts_with('-')),
        );
        Some(duration)
    }

    /// Luxon's unit getter: an undefined or zero unit reads as zero.
    fn get(&self, unit: Unit) -> f64 {
        self.values[unit.index()]
            .filter(|value| !value.is_nan())
            .unwrap_or(0.0)
    }

    fn set(&mut self, unit: Unit, value: f64) {
        self.values[unit.index()] = Some(value);
    }

    fn negate(self) -> Self {
        self.map_units(|value| if value == 0.0 { 0.0 } else { -value })
    }

    fn map_units(self, map: impl Fn(f64) -> f64) -> Self {
        Self {
            values: self.values.map(|value| value.map(&map)),
        }
    }

    fn plus(self, other: Self) -> Self {
        let mut sum = Self::default();
        for unit in UNITS {
            let index = unit.index();
            if self.values[index].is_some() || other.values[index].is_some() {
                sum.set(unit, self.get(unit) + other.get(unit));
            }
        }
        sum
    }

    /// Luxon `toMillis` (`durationToMillis`).
    fn to_millis(self) -> f64 {
        duration_values_millis(&self.values)
    }

    /// Luxon `as(unit)`.
    fn as_unit(self, unit: Unit) -> f64 {
        self.shift_to(&[unit]).get(unit)
    }

    /// Luxon `shiftTo`: carries each larger unit down into the next target
    /// unit, keeps leftovers as a fraction of the last target, normalizes.
    fn shift_to(self, targets: &[Unit]) -> Self {
        let mut built = [None; 9];
        let mut accumulated: [Option<f64>; 9] = [None; 9];
        let mut last = None;
        for unit in UNITS {
            if targets.contains(&unit) {
                last = Some(unit);
                let mut own = 0.0;
                for (from, carried) in UNITS.iter().zip(accumulated.iter_mut())
                {
                    if let Some(carried) = carried {
                        own += conversion(*from, unit) * *carried;
                        *carried = 0.0;
                    }
                }
                if let Some(value) = self.values[unit.index()] {
                    own += value;
                }
                let whole = own.trunc();
                built[unit.index()] = Some(whole);
                accumulated[unit.index()] =
                    Some((own * 1000.0 - whole * 1000.0) / 1000.0);
            } else if let Some(value) = self.values[unit.index()] {
                accumulated[unit.index()] = Some(value);
            }
        }
        if let Some(last) = last {
            for (from, carried) in UNITS.iter().zip(accumulated) {
                let Some(carried) = carried.filter(|carried| *carried != 0.0)
                else {
                    continue;
                };
                let slot = built[last.index()].get_or_insert(0.0);
                *slot += if *from == last {
                    carried
                } else {
                    carried / conversion(last, *from)
                };
            }
        }
        normalize_values(&mut built);
        Self { values: built }
    }

    fn normalize(self) -> Self {
        let mut values = self.values;
        normalize_values(&mut values);
        Self { values }
    }

    /// Luxon `toISO`.
    fn to_iso(self) -> Option<String> {
        let parts = UNITS.map(|unit| self.get(unit));
        if parts.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let [years, quarters, months, weeks, days, hours, minutes, seconds, millis] =
            parts;
        let mut iso = String::from("P");
        let mut push = |value: f64, designator: char| {
            iso.push_str(&js_number(value));
            iso.push(designator);
        };
        if years != 0.0 {
            push(years, 'Y');
        }
        if months != 0.0 || quarters != 0.0 {
            push(months + quarters * 3.0, 'M');
        }
        if weeks != 0.0 {
            push(weeks, 'W');
        }
        if days != 0.0 {
            push(days, 'D');
        }
        let has_time =
            hours != 0.0 || minutes != 0.0 || seconds != 0.0 || millis != 0.0;
        if has_time {
            iso.push('T');
        }
        let mut push = |value: f64, designator: char| {
            iso.push_str(&js_number(value));
            iso.push(designator);
        };
        if hours != 0.0 {
            push(hours, 'H');
        }
        if minutes != 0.0 {
            push(minutes, 'M');
        }
        if seconds != 0.0 || millis != 0.0 {
            let rounded = ((seconds + millis / 1000.0) * 1000.0 + 0.5).floor();
            push(rounded / 1000.0, 'S');
        }
        if iso == "P" {
            iso.push_str("T0S");
        }
        Some(iso)
    }
}

/// Dataview's `normalizeDuration`: `shiftToAll().normalize()`.
fn normalize_duration(duration: LuxonDuration) -> LuxonDuration {
    duration
        .shift_to(&[
            Unit::Years,
            Unit::Months,
            Unit::Weeks,
            Unit::Days,
            Unit::Hours,
            Unit::Minutes,
            Unit::Seconds,
            Unit::Milliseconds,
        ])
        .normalize()
}

fn duration_values_millis(values: &[Option<f64>; 9]) -> f64 {
    UNITS
        .iter()
        .zip(values)
        .filter_map(|(unit, value)| {
            value
                .filter(|value| *value != 0.0 && !value.is_nan())
                .map(|value| value * unit.casual_millis())
        })
        .sum()
}

/// Luxon 3.4.3 `normalizeValues`: roll each defined unit's overflow up into
/// the next larger defined unit, then push fractions back down.
fn normalize_values(values: &mut [Option<f64>; 9]) {
    let factor = if duration_values_millis(values) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let mut previous: Option<Unit> = None;
    for unit in UNITS.into_iter().rev() {
        if values[unit.index()].is_none() {
            continue;
        }
        if let Some(smaller) = previous {
            let smaller_value = values[smaller.index()].unwrap_or(0.0) * factor;
            let conversion = conversion(unit, smaller);
            let roll_up = (smaller_value / conversion).floor();
            if let Some(value) = values[unit.index()].as_mut() {
                *value += roll_up * factor;
            }
            if let Some(value) = values[smaller.index()].as_mut() {
                *value -= roll_up * conversion * factor;
            }
        }
        previous = Some(unit);
    }
    previous = None;
    for unit in UNITS {
        if values[unit.index()].is_none() {
            continue;
        }
        if let Some(larger) = previous {
            let fraction = values[larger.index()].unwrap_or(0.0) % 1.0;
            if let Some(value) = values[larger.index()].as_mut() {
                *value -= fraction;
            }
            if let Some(value) = values[unit.index()].as_mut() {
                *value += fraction * conversion(larger, unit);
            }
        }
        previous = Some(unit);
    }
}

/// JavaScript's number-to-string for the values Luxon prints.
fn js_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EASTERN: LocalZone =
        LocalZone::Configured(chrono_tz::America::New_York);

    fn instant(text: &str) -> DataviewInstant {
        parse_date_text(text).unwrap_or_else(|| panic!("date text: {text}"))
    }

    fn diff_iso(left: &str, right: &str) -> String {
        let duration =
            diff(instant(left), instant(right), EASTERN).expect("diff");
        normalize_duration(duration).to_iso().expect("iso")
    }

    fn plus_text(date: &str, duration: &str) -> String {
        let duration = LuxonDuration::from_iso(duration).expect("duration");
        let shifted = plus(instant(date), &duration, EASTERN).expect("plus");
        match format_instant(shifted, false) {
            DataviewValue::DateTime(text) => text,
            other => panic!("unexpected {other:?}"),
        }
    }

    fn normalized_iso(text: &str) -> String {
        normalize_duration(LuxonDuration::from_iso(text).expect("duration"))
            .to_iso()
            .expect("iso")
    }

    // Expected values were checked against the Luxon 3.4.3 bundled in
    // Dataview 0.5.68, evaluated with TZ=America/New_York.

    #[test]
    fn dataview_literal_grammar_reads_partial_datetimes() {
        for (text, local, has_time) in [
            ("2026-12-14", "2026-12-14T00:00:00", false),
            ("2026-12-14T19", "2026-12-14T19:00:00", true),
            ("2026-12-14T19:15", "2026-12-14T19:15:00", true),
            ("2026-12-14T19:15:42", "2026-12-14T19:15:42", true),
            ("2026-12-14T19:15:42.250", "2026-12-14T19:15:42.250", true),
        ] {
            let (parsed, timed) = parse_dataview_literal(text)
                .unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                parsed.local.format("%Y-%m-%dT%H:%M:%S%.f").to_string(),
                local.trim_end_matches(".000"),
                "{text}"
            );
            assert_eq!(parsed.zone, Zone::Local, "{text}");
            assert_eq!(timed, has_time, "{text}");
        }
        for (text, offset) in [
            ("2026-12-14T19:15:00Z", 0),
            ("2026-12-14T19:15:00+05:30", 19_800),
            ("2026-12-14T19:15:00-5", -18_000),
            ("2026-12-14T19:15:00.125-04:00", -14_400),
        ] {
            let (parsed, _) = parse_dataview_literal(text)
                .unwrap_or_else(|| panic!("{text}"));
            assert_eq!(parsed.zone, Zone::Fixed(offset), "{text}");
        }
    }

    #[test]
    fn dataview_literal_grammar_rejects_what_dataview_leaves_as_text() {
        for text in [
            "2026-12",
            "2026-12-1",
            "2026-12-14T",
            "2026-12-14T1",
            "2026-12-14T19:",
            "2026-12-14T19:15Z",
            "2026-12-14T19:15:00.",
            "2026-12-14T19:15:00.12",
            "2026-12-14T19:15:00[America/New_York]",
            "2026-12-14 19:15",
            "2026-02-30T10:00",
            "2026-12-14T25:00",
            "20261-12-14",
            "2026-12-14T19:15 ",
        ] {
            assert!(parse_dataview_literal(text).is_none(), "{text}");
        }
        assert!(is_dataview_datetime_literal("2026-12-14T19:15"));
        assert!(!is_dataview_datetime_literal("2026-12-14"));
    }

    #[test]
    fn date_minus_date_matches_luxon_diff_and_iso() {
        for (left, right, iso) in [
            ("2026-12-14T19:42", "2026-12-14T19:15", "PT27M"),
            ("2026-12-14T19:15", "2026-12-14T19:42", "PT-27M"),
            ("2026-12-15T01:10", "2026-12-14T23:50", "PT1H20M"),
            ("2026-12-14T19:15", "2026-12-14T19:15", "PT0S"),
            ("2026-12-14T19:15", "2026-12-14", "PT19H15M"),
            ("2026-12-24", "2026-12-14", "P1W3D"),
            ("2026-12-14T09:00", "2026-11-01T08:30", "P1M1W6DT30M"),
            ("2026-12-14", "2025-12-14", "P1Y"),
            ("2026-03-01", "2026-01-31", "P1M1D"),
            ("2026-12-14T19:15:30.500", "2026-12-14T19:15", "PT30.5S"),
            ("2027-02-03T04:05", "2026-01-31T23:59", "P1Y2DT4H6M"),
            ("2026-01-31T23:59", "2027-02-03T04:05", "P-1Y-2DT-4H-6M"),
        ] {
            assert_eq!(diff_iso(left, right), iso, "{left} - {right}");
        }
    }

    #[test]
    fn date_minus_date_follows_bob_local_dst_like_luxon() {
        // America/New_York springs forward on 2026-03-08 and falls back on
        // 2026-11-01; Luxon measures elapsed time inside a day.
        assert_eq!(diff_iso("2026-03-08T12:00", "2026-03-08T00:00"), "PT11H");
        assert_eq!(diff_iso("2026-11-01T12:00", "2026-11-01T00:00"), "PT13H");
        assert_eq!(diff_iso("2026-03-09T00:00", "2026-03-08T00:00"), "P1D");
    }

    #[test]
    fn date_plus_duration_moves_calendar_then_instant() {
        for (date, duration, shifted) in [
            ("2026-12-14T19:15", "PT1H", "2026-12-14T20:15:00"),
            ("2026-12-14T23:50", "PT20M", "2026-12-15T00:10:00"),
            ("2026-01-31T10:00", "P1M", "2026-02-28T10:00:00"),
            ("2026-03-07T12:00", "P1D", "2026-03-08T12:00:00"),
            ("2026-03-07T12:00", "PT24H", "2026-03-08T13:00:00"),
            ("2026-12-14T19:15:00Z", "PT90M", "2026-12-14T20:45:00Z"),
            (
                "2026-12-14T19:15:00+05:30",
                "P1D",
                "2026-12-15T19:15:00+05:30",
            ),
            ("2026-12-14T19:15", "PT0.25S", "2026-12-14T19:15:00.250"),
            ("2026-01-31T10:00", "P1.5M", "2026-03-15T11:00:00"),
        ] {
            assert_eq!(
                plus_text(date, duration),
                shifted,
                "{date} + {duration}"
            );
        }
    }

    #[test]
    fn normalize_matches_luxon_casual_rollups() {
        for (duration, iso) in [
            ("PT90M", "PT1H30M"),
            ("P10D", "P1W3D"),
            ("P30D", "P1M2D"),
            ("PT0.5H", "PT30M"),
            ("P14M", "P1Y2M"),
            ("-PT27M", "PT-27M"),
            ("PT-27M", "PT-27M"),
            ("P35D", "P1M1W"),
            ("P400D", "P1Y2M1W1D"),
            ("PT1.5S", "PT1.5S"),
        ] {
            assert_eq!(normalized_iso(duration), iso, "{duration}");
        }
    }

    #[test]
    fn duration_units_read_whole_lengths() {
        let duration = DataviewValue::Duration("PT1H20M".to_string());
        for (field, expected) in [
            ("minutes", DataviewValue::Number(80.into())),
            ("minute", DataviewValue::Number(80.into())),
            ("hours", number_from_f64_smart(80.0 / 60.0)),
            ("seconds", DataviewValue::Number(4800.into())),
            ("week", DataviewValue::Null),
            ("nope", DataviewValue::Null),
        ] {
            assert_eq!(duration_member(&duration, field), expected, "{field}");
        }
        let year = DataviewValue::Duration("P1Y".to_string());
        assert_eq!(
            duration_member(&year, "weeks"),
            DataviewValue::Number(52.into())
        );
        assert_eq!(
            duration_member(&year, "days"),
            DataviewValue::Number(365.into())
        );
    }

    #[test]
    fn date_members_read_the_wall_clock() {
        let created = DataviewValue::DateTime("2026-12-14T19:15".to_string());
        for (field, expected) in [
            ("year", 2026),
            ("month", 12),
            ("day", 14),
            ("hour", 19),
            ("minute", 15),
            ("second", 0),
            ("millisecond", 0),
            ("weekday", 1),
            ("week", 3),
            ("weekyear", 51),
        ] {
            assert_eq!(
                date_member(&created, field),
                DataviewValue::Number(expected.into()),
                "{field}"
            );
        }
        assert_eq!(date_member(&created, "hours"), DataviewValue::Null);
        let zoned =
            DataviewValue::DateTime("2026-06-01T09:30:00-04:00".to_string());
        assert_eq!(
            date_member(&zoned, "hour"),
            DataviewValue::Number(9.into())
        );
        let plain = DataviewValue::Date("2026-12-14".to_string());
        assert_eq!(
            date_member(&plain, "hour"),
            DataviewValue::Number(0.into())
        );
    }

    #[test]
    fn mixed_date_values_compare_chronologically() {
        let date = DataviewValue::Date("2026-12-14".to_string());
        let midnight = DataviewValue::DateTime("2026-12-14T00:00".to_string());
        let evening = DataviewValue::DateTime("2026-12-14T19:15".to_string());
        let evening_seconds =
            DataviewValue::DateTime("2026-12-14T19:15:00".to_string());
        let utc = DataviewValue::DateTime("2026-12-14T19:15:00Z".to_string());
        let shifted =
            DataviewValue::DateTime("2026-12-14T14:15:00-05:00".to_string());
        assert_eq!(
            compare_date_values(&date, &midnight),
            Some(Ordering::Equal)
        );
        assert_eq!(compare_date_values(&date, &evening), Some(Ordering::Less));
        assert_eq!(
            compare_date_values(&evening, &evening_seconds),
            Some(Ordering::Equal)
        );
        assert_eq!(compare_date_values(&utc, &shifted), Some(Ordering::Equal));
        assert_eq!(
            compare_date_values(&date, &DataviewValue::String("x".into())),
            None
        );
        assert_eq!(
            compare_duration_values(
                &DataviewValue::Duration("PT90M".into()),
                &DataviewValue::Duration("PT1H30M".into())
            ),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare_duration_values(
                &DataviewValue::Duration("PT27M".into()),
                &DataviewValue::Duration("PT3H".into())
            ),
            Some(Ordering::Less)
        );
    }

    #[test]
    fn shifted_plain_dates_stay_dates_at_midnight() {
        let date = DataviewValue::Date("2026-12-14".to_string());
        assert_eq!(
            temporal_add(&date, &DataviewValue::Duration("P1D".into())),
            Some(DataviewValue::Date("2026-12-15".to_string()))
        );
        assert_eq!(
            temporal_subtract(&date, &DataviewValue::Duration("PT1H".into())),
            Some(DataviewValue::DateTime("2026-12-13T23:00:00".to_string()))
        );
        assert_eq!(
            temporal_add(&date, &DataviewValue::String("x".into())),
            None
        );
    }

    #[test]
    fn duration_arithmetic_normalizes_like_dataview() {
        let hour = DataviewValue::Duration("PT1H".to_string());
        let forty = DataviewValue::Duration("PT40M".to_string());
        assert_eq!(
            temporal_add(&hour, &forty),
            Some(DataviewValue::Duration("PT1H40M".to_string()))
        );
        assert_eq!(
            temporal_subtract(&forty, &hour),
            Some(DataviewValue::Duration("PT-20M".to_string()))
        );
        assert_eq!(
            temporal_multiply(&forty, &DataviewValue::Number(3.into())),
            Some(DataviewValue::Duration("PT2H".to_string()))
        );
        assert_eq!(
            temporal_divide(&hour, &DataviewValue::Number(2.into())),
            Some(DataviewValue::Duration("PT30M".to_string()))
        );
        assert_eq!(
            temporal_divide(&DataviewValue::Number(2.into()), &hour),
            None
        );
    }
}
