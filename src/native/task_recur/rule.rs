//! Parsing, date math, and plain-English labels for Tasks recurrence rules.
//!
//! Grammar (case-insensitive, optional trailing `when done`):
//! `every [N] day(s)|week(s)|month(s)|year(s)`, `every weekday`,
//! `every [N] week(s) on <Day>[, <Day>...]`,
//! `every [N] month(s) on [the] <spec> [and <spec>...]` where a spec is an
//! ordinal day (`1st`), `last`, a weekday (`Tuesday`), or an ordinal weekday
//! (`2nd Wednesday`, `last Friday`, `2nd last Friday`),
//! `every <Month> [and <Month>...] on [the] <spec>...` and
//! `every [N] year(s) on <Month> [and <Month>...] [<spec>...]`.
//!
//! Anything else returns [`RuleError::Unsupported`] naming the rule, so a
//! close path can refuse loudly instead of guessing. A rule with no due,
//! scheduled, or start date returns [`RuleError::Undated`].

use chrono::{Datelike, NaiveDate, Weekday};
use std::fmt;

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// The dates on one occurrence that a rule advances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TaskDates {
    pub(crate) start: Option<NaiveDate>,
    pub(crate) scheduled: Option<NaiveDate>,
    pub(crate) due: Option<NaiveDate>,
}

impl TaskDates {
    /// The reference date Tasks advances: due, then scheduled, then start.
    pub(crate) fn reference(self) -> Option<NaiveDate> {
        self.due.or(self.scheduled).or(self.start)
    }
}

/// Why a recurrence rule cannot produce next dates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuleError {
    /// The rule text is outside the grammar [`parse_rule`] understands.
    Unsupported { text: String },
    /// The rule parsed but the task carries no due, scheduled, or start date.
    Undated { rule: String },
}

impl fmt::Display for RuleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { text } => {
                write!(formatter, "unsupported recurrence rule: '{text}'")
            }
            Self::Undated { rule } => write!(
                formatter,
                "recurring task has no due, scheduled, or start date for rule '{rule}'"
            ),
        }
    }
}

impl std::error::Error for RuleError {}

/// A parsed recurrence rule plus its canonical Tasks English text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) kind: RuleKind,
    pub(crate) when_done: bool,
    pub(crate) canonical: String,
}

/// The structural shape of a recurrence rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuleKind {
    Daily {
        interval: u32,
    },
    Weekday,
    Weekly {
        interval: u32,
        days: Vec<Weekday>,
    },
    Monthly {
        interval: u32,
        on: Option<MonthOn>,
    },
    Yearly {
        interval: u32,
        named: Option<YearNamed>,
    },
}

/// One day-or-weekday selector inside a monthly or yearly `on` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MonthDay {
    Day(u32),
    Last,
}

/// One weekday selector inside a monthly or yearly `on` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MonthWeekday {
    /// The nth weekday of the month, 1-based (`2nd Wednesday`).
    Nth { n: u32, weekday: Weekday },
    /// The nth weekday from the end (`last Friday` is `n: 1`).
    NthLast { n: u32, weekday: Weekday },
    /// Every such weekday of the month (`every month on the Tuesday`).
    Every { weekday: Weekday },
}

/// The `on ...` clause of a monthly rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonthOn {
    pub(crate) days: Vec<MonthDay>,
    pub(crate) weekdays: Vec<MonthWeekday>,
}

/// A yearly rule naming months, such as `every January on the 2nd Monday`.
/// Empty `days` and `weekdays` means the base day-of-month in each month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YearNamed {
    pub(crate) months: Vec<u32>,
    pub(crate) days: Vec<MonthDay>,
    pub(crate) weekdays: Vec<MonthWeekday>,
}

/// Parse Tasks English into a [`Rule`], refusing anything outside the
/// grammar by name.
pub(crate) fn parse_rule(text: &str) -> Result<Rule, RuleError> {
    let unsupported = || RuleError::Unsupported {
        text: text.trim().to_string(),
    };
    let (canonical, when_done) =
        lexical_normalize(text).ok_or_else(unsupported)?;
    let core = if when_done {
        canonical
            .strip_suffix(" when done")
            .expect("lexical appends the suffix it reports")
    } else {
        canonical.as_str()
    };
    let kind = parse_structural(core).ok_or_else(unsupported)?;
    Ok(Rule {
        kind,
        when_done,
        canonical,
    })
}

/// Normalize a rule to canonical Tasks English, or `None` when Bob refuses it.
///
/// This is the one normalizer: `dataview::tasks` delegates here so the index
/// and the engine can never disagree.
pub(crate) fn normalize_rule_text(text: &str) -> Option<String> {
    parse_rule(text).ok().map(|rule| rule.canonical)
}

/// Lexical pass: validate words and standardize case and spacing.
/// Returns the canonical text plus whether `when done` was present.
fn lexical_normalize(text: &str) -> Option<(String, bool)> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    if words.len() < 2 || !words[0].eq_ignore_ascii_case("every") {
        return None;
    }
    let when_done = words.len() >= 2
        && words[words.len() - 2].eq_ignore_ascii_case("when")
        && words[words.len() - 1].eq_ignore_ascii_case("done");
    let rule_words = if when_done {
        &words[..words.len() - 2]
    } else {
        &words[..]
    };
    if rule_words.len() < 2 {
        return None;
    }
    let second = rule_words[1].to_ascii_lowercase();
    let mut normalized =
        if WEEKDAYS.contains(&second.as_str()) && rule_words.len() == 2 {
            format!("every week on {}", title_case(&second))
        } else {
            let valid_base = matches!(
                second.as_str(),
                "day"
                    | "days"
                    | "weekday"
                    | "weekdays"
                    | "week"
                    | "weeks"
                    | "month"
                    | "months"
                    | "year"
                    | "years"
            ) || MONTHS.contains(&second.as_str())
                || (second.parse::<u32>().is_ok_and(|interval| interval > 0)
                    && rule_words.get(2).is_some_and(|unit| {
                        matches!(
                            unit.to_ascii_lowercase().as_str(),
                            "day"
                                | "days"
                                | "week"
                                | "weeks"
                                | "month"
                                | "months"
                                | "year"
                                | "years"
                        )
                    }));
            if !valid_base {
                return None;
            }
            normalize_words(rule_words)?
        };
    if when_done {
        normalized.push_str(" when done");
    }
    Some((normalized, when_done))
}

fn normalize_words(words: &[&str]) -> Option<String> {
    let mut output = Vec::with_capacity(words.len());
    for (index, word) in words.iter().enumerate() {
        let punctuation =
            word.chars().rev().take_while(|value| *value == ',').count();
        let bare = &word[..word.len() - punctuation];
        let lower = bare.to_ascii_lowercase();
        let normalized = if WEEKDAYS.contains(&lower.as_str())
            || MONTHS.contains(&lower.as_str())
        {
            title_case(&lower)
        } else if lower.parse::<u32>().is_ok()
            || is_ordinal(&lower)
            || matches!(
                lower.as_str(),
                "every"
                    | "day"
                    | "days"
                    | "weekday"
                    | "weekdays"
                    | "week"
                    | "weeks"
                    | "month"
                    | "months"
                    | "year"
                    | "years"
                    | "on"
                    | "the"
                    | "last"
                    | "and"
            )
        {
            lower
        } else {
            return None;
        };
        if index == 0 && normalized != "every" {
            return None;
        }
        output.push(format!("{normalized}{}", ",".repeat(punctuation)));
    }
    Some(output.join(" "))
}

fn is_ordinal(value: &str) -> bool {
    ["st", "nd", "rd", "th"].iter().any(|suffix| {
        value.strip_suffix(suffix).is_some_and(|number| {
            !number.is_empty() && number.parse::<u32>().is_ok()
        })
    })
}

fn title_case(value: &str) -> String {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    format!("{}{}", first.to_ascii_uppercase(), characters.as_str())
}

fn parse_weekday(token: &str) -> Option<Weekday> {
    match token.to_ascii_lowercase().as_str() {
        "monday" => Some(Weekday::Mon),
        "tuesday" => Some(Weekday::Tue),
        "wednesday" => Some(Weekday::Wed),
        "thursday" => Some(Weekday::Thu),
        "friday" => Some(Weekday::Fri),
        "saturday" => Some(Weekday::Sat),
        "sunday" => Some(Weekday::Sun),
        _ => None,
    }
}

fn parse_month(token: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|month| *month == token.to_ascii_lowercase())
        .map(|index| index as u32 + 1)
}

/// An ordinal (`1st`) or bare cardinal (`15`) day-of-month, 1-based.
fn parse_day_number(token: &str) -> Option<u32> {
    let lower = token.to_ascii_lowercase();
    if let Ok(number) = lower.parse::<u32>() {
        return (1..=31).contains(&number).then_some(number);
    }
    if !is_ordinal(&lower) {
        return None;
    }
    let digits = lower
        .strip_suffix("st")
        .or_else(|| lower.strip_suffix("nd"))
        .or_else(|| lower.strip_suffix("rd"))
        .or_else(|| lower.strip_suffix("th"))
        .expect("ordinal has a checked suffix");
    let number = digits.parse::<u32>().ok()?;
    (1..=31).contains(&number).then_some(number)
}

fn strip_commas(token: &str) -> &str {
    token.trim_end_matches(',')
}

/// Structural pass over lexically canonical tokens (no `when done` suffix).
fn parse_structural(core: &str) -> Option<RuleKind> {
    let tokens = core.split_whitespace().collect::<Vec<_>>();
    if tokens.first() != Some(&"every") || tokens.len() < 2 {
        return None;
    }
    let mut position = 1;
    let mut interval = 1;
    if let Ok(number) = strip_commas(tokens[1]).parse::<u32>() {
        if number == 0 {
            return None;
        }
        interval = number;
        position = 2;
    }
    let unit = strip_commas(tokens.get(position)?).to_ascii_lowercase();
    position += 1;
    let rest = &tokens[position..];
    match unit.as_str() {
        "day" | "days" => {
            if !rest.is_empty() {
                return None;
            }
            Some(RuleKind::Daily { interval })
        }
        "weekday" | "weekdays" => {
            if interval != 1 || !rest.is_empty() {
                return None;
            }
            Some(RuleKind::Weekday)
        }
        "week" | "weeks" => {
            if rest.is_empty() {
                return Some(RuleKind::Weekly {
                    interval,
                    days: Vec::new(),
                });
            }
            if !strip_commas(rest[0]).eq_ignore_ascii_case("on") {
                return None;
            }
            let mut days = Vec::new();
            for token in &rest[1..] {
                let bare = strip_commas(token);
                if bare.eq_ignore_ascii_case("and") {
                    continue;
                }
                days.push(parse_weekday(bare)?);
            }
            if days.is_empty() {
                return None;
            }
            Some(RuleKind::Weekly { interval, days })
        }
        "month" | "months" => {
            if rest.is_empty() {
                return Some(RuleKind::Monthly { interval, on: None });
            }
            Some(RuleKind::Monthly {
                interval,
                on: Some(parse_month_on(rest)?),
            })
        }
        "year" | "years" => {
            if rest.is_empty() {
                return Some(RuleKind::Yearly {
                    interval,
                    named: None,
                });
            }
            Some(RuleKind::Yearly {
                interval,
                named: Some(parse_year_on(rest)?),
            })
        }
        _ => {
            if interval != 1 {
                // `every 2 Januarys` and friends are outside the grammar.
                return None;
            }
            parse_year_months(&tokens[1..]).map(|named| RuleKind::Yearly {
                interval: 1,
                named: Some(named),
            })
        }
    }
}

/// Parse `on [the] <spec> [and <spec>...]` for a monthly rule.
fn parse_month_on(tokens: &[&str]) -> Option<MonthOn> {
    if !strip_commas(tokens.first()?).eq_ignore_ascii_case("on") {
        return None;
    }
    let mut specs = &tokens[1..];
    if specs
        .first()
        .is_some_and(|token| strip_commas(token).eq_ignore_ascii_case("the"))
    {
        specs = &specs[1..];
    }
    let (days, weekdays) = parse_day_specs(specs)?;
    if days.is_empty() && weekdays.is_empty() {
        return None;
    }
    Some(MonthOn { days, weekdays })
}

/// Parse `on <Month> [and <Month>...] [<spec>...]` for a yearly rule.
fn parse_year_on(tokens: &[&str]) -> Option<YearNamed> {
    if !strip_commas(tokens.first()?).eq_ignore_ascii_case("on") {
        return None;
    }
    let mut months = Vec::new();
    let mut position = 1;
    while position < tokens.len() {
        let bare = strip_commas(tokens[position]);
        if bare.eq_ignore_ascii_case("and") {
            position += 1;
            continue;
        }
        if let Some(month) = parse_month(bare) {
            months.push(month);
            position += 1;
        } else {
            break;
        }
    }
    if months.is_empty() {
        // `every year on Monday` reads yearly but behaves weekly in Tasks;
        // Bob refuses it by name instead of surprising Bryan.
        return None;
    }
    let (days, weekdays) = parse_day_specs(&tokens[position..])?;
    for day in &days {
        if let MonthDay::Day(number) = day {
            let widest = months.iter().map(|month| max_month_day(*month)).max();
            if widest.is_none_or(|widest| *number > widest) {
                return None;
            }
        }
    }
    Some(YearNamed {
        months,
        days,
        weekdays,
    })
}

/// Parse `<Month> [and <Month>...] on [the] <spec>...` (shape with the month
/// up front, such as `every January on the 2nd Monday`).
fn parse_year_months(tokens: &[&str]) -> Option<YearNamed> {
    let mut months = Vec::new();
    let mut position = 0;
    while position < tokens.len() {
        let bare = strip_commas(tokens[position]);
        if bare.eq_ignore_ascii_case("and") {
            position += 1;
            continue;
        }
        if let Some(month) = parse_month(bare) {
            months.push(month);
            position += 1;
            continue;
        }
        break;
    }
    if months.is_empty() {
        return None;
    }
    if position == tokens.len() {
        // `every January`: the base day-of-month in each listed month.
        return Some(YearNamed {
            months,
            days: Vec::new(),
            weekdays: Vec::new(),
        });
    }
    let on = parse_month_on(&tokens[position..])?;
    Some(YearNamed {
        months,
        days: on.days,
        weekdays: on.weekdays,
    })
}

/// Parse day specs such as `1st`, `last`, `Tuesday`, `2nd Wednesday`,
/// `last Friday`, and `2nd last Friday`, separated by `and`/commas.
fn parse_day_specs(
    tokens: &[&str],
) -> Option<(Vec<MonthDay>, Vec<MonthWeekday>)> {
    let mut days = Vec::new();
    let mut weekdays = Vec::new();
    let mut position = 0;
    while position < tokens.len() {
        let bare = strip_commas(tokens[position]);
        if bare.eq_ignore_ascii_case("and") {
            position += 1;
            continue;
        }
        let lower = bare.to_ascii_lowercase();
        if let Some(weekday) = parse_weekday(bare) {
            weekdays.push(MonthWeekday::Every { weekday });
            position += 1;
            continue;
        }
        if lower == "last" {
            if let Some(weekday) = tokens
                .get(position + 1)
                .and_then(|next| parse_weekday(strip_commas(next)))
            {
                weekdays.push(MonthWeekday::NthLast { n: 1, weekday });
                position += 2;
            } else {
                days.push(MonthDay::Last);
                position += 1;
            }
            continue;
        }
        let number = parse_day_number(bare)?;
        let first = tokens
            .get(position + 1)
            .map(|next| strip_commas(next).to_ascii_lowercase());
        let second = tokens
            .get(position + 2)
            .and_then(|next| parse_weekday(strip_commas(next)));
        if first.as_deref() == Some("last") {
            let weekday = second?;
            if !(1..=5).contains(&number) {
                return None;
            }
            weekdays.push(MonthWeekday::NthLast { n: number, weekday });
            position += 3;
        } else if let Some(weekday) = tokens
            .get(position + 1)
            .and_then(|next| parse_weekday(strip_commas(next)))
        {
            // A bare cardinal never takes a weekday (`January 15 Monday`
            // is not Tasks English); ordinals do (`2nd Wednesday`).
            if !is_ordinal(&lower) || !(1..=5).contains(&number) {
                return None;
            }
            weekdays.push(MonthWeekday::Nth { n: number, weekday });
            position += 2;
        } else {
            days.push(MonthDay::Day(number));
            position += 1;
        }
    }
    Some((days, weekdays))
}

/// Advance one occurrence: the next dates for the reference, keeping every
/// other present date at its day offset from the reference.
///
/// The reference is the due date, then scheduled, then start. `when done`
/// rules count from the gesture day; fixed-cadence rules count from the
/// reference itself, exactly as Tasks does.
pub(crate) fn next_dates(
    rule: &Rule,
    dates: &TaskDates,
    gesture_day: NaiveDate,
) -> Result<TaskDates, RuleError> {
    let reference = dates.reference().ok_or_else(|| RuleError::Undated {
        rule: rule.canonical.clone(),
    })?;
    let base = if rule.when_done {
        gesture_day
    } else {
        reference
    };
    let next_reference =
        next_reference_date(&rule.kind, base).ok_or_else(|| {
            RuleError::Unsupported {
                text: rule.canonical.clone(),
            }
        })?;
    let shifted = |date: Option<NaiveDate>| {
        date.map(|date| {
            next_reference
                + chrono::Duration::days(
                    date.signed_duration_since(reference).num_days(),
                )
        })
    };
    Ok(TaskDates {
        start: shifted(dates.start),
        scheduled: shifted(dates.scheduled),
        due: shifted(dates.due),
    })
}

/// The next `n` runs after `dates`, each computed from the previous run.
/// A `when done` rule completes each run on its own reference date.
///
/// The Rust half of `api.taskRecur.upcoming`. The Task Card Repeat
/// stage calls the JS twin, and the shared vectors pin both. Capture `%r`
/// (a follow-up) is the first planned Rust caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn upcoming(
    rule: &Rule,
    dates: &TaskDates,
    gesture_day: NaiveDate,
    count: usize,
) -> Result<Vec<TaskDates>, RuleError> {
    let mut runs = Vec::with_capacity(count);
    let mut current = *dates;
    let mut gesture = gesture_day;
    for _ in 0..count {
        let next = next_dates(rule, &current, gesture)?;
        if rule.when_done {
            gesture = next.reference().expect("next run is dated");
        }
        current = next;
        runs.push(next);
    }
    Ok(runs)
}

/// The first run strictly after `day`, for skipping missed runs of an
/// overdue fixed-cadence row. A `when done` rule simply counts from `day`.
///
/// The Rust half of `api.taskRecur.firstOnOrAfter`. The Task Card Repeat
/// stage calls the JS twin, and the shared vectors pin both. Capture `%r`
/// (a follow-up) is the first planned Rust caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn first_on_or_after(
    rule: &Rule,
    dates: &TaskDates,
    day: NaiveDate,
) -> Result<TaskDates, RuleError> {
    if rule.when_done {
        return next_dates(rule, dates, day);
    }
    let mut current = *dates;
    for _ in 0..5000 {
        let next = next_dates(rule, &current, day)?;
        if next.reference().is_some_and(|reference| reference > day) {
            return Ok(next);
        }
        current = next;
    }
    Err(RuleError::Unsupported {
        text: rule.canonical.clone(),
    })
}

/// The first reference date strictly after `base` for `kind`.
fn next_reference_date(kind: &RuleKind, base: NaiveDate) -> Option<NaiveDate> {
    match kind {
        RuleKind::Daily { interval } => {
            base.checked_add_days(chrono::Days::new((*interval).into()))
        }
        RuleKind::Weekday => {
            let mut candidate = base;
            for _ in 0..7 {
                candidate = candidate.succ_opt()?;
                if !matches!(candidate.weekday(), Weekday::Sat | Weekday::Sun) {
                    return Some(candidate);
                }
            }
            None
        }
        RuleKind::Weekly { interval, days } => {
            if days.is_empty() {
                return base.checked_add_days(chrono::Days::new(
                    u64::from(*interval) * 7,
                ));
            }
            let monday = base.checked_sub_days(chrono::Days::new(
                base.weekday().num_days_from_monday().into(),
            ))?;
            let mut best: Option<NaiveDate> = None;
            for cycle in 0u32..=(*interval).max(1) {
                for weekday in days {
                    let candidate =
                        monday.checked_add_days(chrono::Days::new(
                            u64::from(cycle) * u64::from(*interval) * 7
                                + u64::from(weekday.num_days_from_monday()),
                        ))?;
                    if candidate > base
                        && best.is_none_or(|best| candidate < best)
                    {
                        best = Some(candidate);
                    }
                }
            }
            best
        }
        RuleKind::Monthly { interval, on } => {
            let Some(spec) = on else {
                return add_months(base, *interval).and_then(
                    |(year, month)| {
                        NaiveDate::from_ymd_opt(
                            year,
                            month,
                            base.day().min(days_in_month(year, month)),
                        )
                    },
                );
            };
            for step in 0..60 {
                let (year, month) =
                    add_months(base, interval.saturating_mul(step))?;
                let mut best: Option<NaiveDate> = None;
                for candidate in
                    resolve_month(year, month, &spec.days, &spec.weekdays, None)
                {
                    if candidate > base
                        && best.is_none_or(|best| candidate < best)
                    {
                        best = Some(candidate);
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
            None
        }
        RuleKind::Yearly { interval, named } => {
            let Some(spec) = named else {
                let year = base.year() + i32::try_from(*interval).ok()?;
                return NaiveDate::from_ymd_opt(
                    year,
                    base.month(),
                    base.day().min(days_in_month(year, base.month())),
                );
            };
            let fallback = if spec.days.is_empty() && spec.weekdays.is_empty() {
                Some(base.day())
            } else {
                None
            };
            for step in 0i32..24 {
                let year = base.year()
                    + i32::try_from(*interval).ok()?.checked_mul(step)?;
                let mut best: Option<NaiveDate> = None;
                for month in &spec.months {
                    for candidate in resolve_month(
                        year,
                        *month,
                        &spec.days,
                        &spec.weekdays,
                        fallback,
                    ) {
                        if candidate > base
                            && best.is_none_or(|best| candidate < best)
                        {
                            best = Some(candidate);
                        }
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
            None
        }
    }
}

/// Add `months` months to `date`'s year and month, returning year and month.
fn add_months(date: NaiveDate, months: u32) -> Option<(i32, u32)> {
    let total = (date.month0() as u64) + u64::from(months);
    let year = date.year().checked_add((total / 12) as i32)?;
    Some((year, (total % 12) as u32 + 1))
}

fn max_month_day(month: u32) -> u32 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Resolve day and weekday specs to dates in one month. `fallback_day` fills
/// in the base day-of-month for bare-month yearly rules like `every January`.
fn resolve_month(
    year: i32,
    month: u32,
    days: &[MonthDay],
    weekdays: &[MonthWeekday],
    fallback_day: Option<u32>,
) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let width = days_in_month(year, month);
    for day in days {
        let number = match day {
            MonthDay::Day(number) => *number,
            MonthDay::Last => width,
        };
        if number <= width
            && let Some(date) = NaiveDate::from_ymd_opt(year, month, number)
        {
            out.push(date);
        }
    }
    for spec in weekdays {
        match spec {
            MonthWeekday::Nth { n, weekday } => {
                if let Some(date) = nth_weekday(year, month, *weekday, *n) {
                    out.push(date);
                }
            }
            MonthWeekday::NthLast { n, weekday } => {
                if let Some(date) = nth_last_weekday(year, month, *weekday, *n)
                {
                    out.push(date);
                }
            }
            MonthWeekday::Every { weekday } => {
                let mut current = first_weekday(year, month, *weekday);
                while let Some(date) = current {
                    if date.month() != month {
                        break;
                    }
                    out.push(date);
                    current = date.checked_add_days(chrono::Days::new(7));
                }
            }
        }
    }
    if days.is_empty()
        && weekdays.is_empty()
        && let Some(number) = fallback_day
        && number <= width
        && let Some(date) = NaiveDate::from_ymd_opt(year, month, number)
    {
        out.push(date);
    }
    out
}

fn first_weekday(year: i32, month: u32, weekday: Weekday) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let offset = (weekday.num_days_from_monday() + 7
        - first.weekday().num_days_from_monday())
        % 7;
    first.checked_add_days(chrono::Days::new(offset.into()))
}

fn nth_weekday(
    year: i32,
    month: u32,
    weekday: Weekday,
    n: u32,
) -> Option<NaiveDate> {
    let first = first_weekday(year, month, weekday)?;
    let candidate =
        first.checked_add_days(chrono::Days::new(u64::from(n - 1) * 7))?;
    (candidate.month() == month).then_some(candidate)
}

fn nth_last_weekday(
    year: i32,
    month: u32,
    weekday: Weekday,
    n: u32,
) -> Option<NaiveDate> {
    let width = days_in_month(year, month);
    let last = NaiveDate::from_ymd_opt(year, month, width)?;
    let offset = (last.weekday().num_days_from_monday() + 7
        - weekday.num_days_from_monday())
        % 7;
    let candidate = last.checked_sub_days(chrono::Days::new(offset.into()))?;
    let candidate =
        candidate.checked_sub_days(chrono::Days::new(u64::from(n - 1) * 7))?;
    (candidate.month() == month).then_some(candidate)
}

/// A short plain-English label for a rule, used by the Task Card header and
/// the repeat stage: `daily · when done`, `monthly · 1st`,
/// `weekly · Mon, Fri`.
///
/// The Rust half of `api.taskRecur.describe`. The Task Card header and
/// Repeat stage call the JS twin, and the shared vectors pin both. Capture
/// `%r` (a follow-up) is the first planned Rust caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn describe(rule: &Rule) -> String {
    let mut label = match &rule.kind {
        RuleKind::Daily { interval: 1 } => "daily".to_string(),
        RuleKind::Daily { interval } => format!("every {interval} days"),
        RuleKind::Weekday => "weekdays".to_string(),
        RuleKind::Weekly { interval, days } if days.is_empty() => {
            if *interval == 1 {
                "weekly".to_string()
            } else {
                format!("every {interval} weeks")
            }
        }
        RuleKind::Weekly { interval, days } => {
            let head = if *interval == 1 {
                "weekly".to_string()
            } else {
                format!("every {interval} weeks")
            };
            format!("{head} · {}", short_weekdays(days))
        }
        RuleKind::Monthly { interval, on: None } => {
            if *interval == 1 {
                "monthly".to_string()
            } else {
                format!("every {interval} months")
            }
        }
        RuleKind::Monthly {
            interval,
            on: Some(on),
        } => {
            let head = if *interval == 1 {
                "monthly".to_string()
            } else {
                format!("every {interval} months")
            };
            format!("{head} · {}", describe_month_on(&on.days, &on.weekdays))
        }
        RuleKind::Yearly {
            interval,
            named: None,
        } => {
            if *interval == 1 {
                "yearly".to_string()
            } else {
                format!("every {interval} years")
            }
        }
        RuleKind::Yearly {
            interval,
            named: Some(named),
        } => {
            let head = if *interval == 1 {
                "yearly".to_string()
            } else {
                format!("every {interval} years")
            };
            let months = named
                .months
                .iter()
                .map(|month| short_month(*month))
                .collect::<Vec<_>>()
                .join(", ");
            let specs = describe_month_on(&named.days, &named.weekdays);
            if specs.is_empty() {
                format!("{head} · {months}")
            } else {
                format!("{head} · {months} {specs}")
            }
        }
    };
    if rule.when_done {
        label.push_str(" · when done");
    }
    label
}

fn short_weekdays(days: &[Weekday]) -> String {
    days.iter()
        .map(|day| short_weekday(*day))
        .collect::<Vec<_>>()
        .join(", ")
}

fn short_month(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    }
}

fn ordinal(number: u32) -> String {
    let suffix = match number % 100 {
        11..=13 => "th",
        _ => match number % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{number}{suffix}")
}

fn full_weekday(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn describe_month_on(days: &[MonthDay], weekdays: &[MonthWeekday]) -> String {
    let mut parts = Vec::new();
    for day in days {
        parts.push(match day {
            MonthDay::Day(number) => ordinal(*number),
            MonthDay::Last => "last".to_string(),
        });
    }
    for spec in weekdays {
        parts.push(match spec {
            MonthWeekday::Nth { n, weekday } => {
                format!("{} {}", ordinal(*n), short_weekday(*weekday))
            }
            MonthWeekday::NthLast { n: 1, weekday } => {
                format!("last {}", short_weekday(*weekday))
            }
            MonthWeekday::NthLast { n, weekday } => {
                format!("{} last {}", ordinal(*n), short_weekday(*weekday))
            }
            MonthWeekday::Every { weekday } => {
                format!("{}s", full_weekday(*weekday))
            }
        });
    }
    parts.join(", ")
}

fn short_weekday(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}
