//! Date names: `{yesterday}` and its family, filled in when a template is
//! used.
//!
//! The dates come from the calendar behind `bob periods`, so a template and
//! `bob periods brief` always mean the same week. One word in
//! braces is a name, so a misspelled date is a mistake and not text. Double
//! braces belong to SASE recipes (`{{ bead_id }}`) and pass through byte for
//! byte.

use chrono::{Days, NaiveDate};

use crate::native::{
    note_tasks::bounded_levenshtein, periods::calendar::PeriodId,
};

const DAY_NAMES: [&str; 3] = ["today", "yesterday", "tomorrow"];
const WEEK_NAMES: [&str; 2] = ["this-week", "last-week"];
const QUARTER_NAMES: [&str; 2] = ["this-quarter", "last-quarter"];
const YEAR_NAMES: [&str; 2] = ["this-year", "last-year"];
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
/// Names a quarter's final ISO week.
const QUARTER_WEEK: &str = "last-week";

/// A name in braces that is no date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnknownName {
    pub(crate) name: String,
    /// One-based line of the draft.
    pub(crate) line: usize,
}

impl UnknownName {
    pub(crate) fn message(&self) -> String {
        let name = &self.name;
        match closest_name(name) {
            Some(meant) => format!(
                "`{{{name}}}` is not a date name; did you mean `{{{meant}}}`?"
            ),
            None => format!(
                "`{{{name}}}` is not a date name; single braces are for dates"
            ),
        }
    }
}

/// `draft` with every date name replaced by its date on `today`.
pub(crate) fn fill_dates(
    draft: &str,
    today: NaiveDate,
) -> Result<String, Vec<UnknownName>> {
    let mut filled = String::with_capacity(draft.len());
    let mut unknown = Vec::new();
    for (index, line) in draft.split_inclusive('\n').enumerate() {
        let mut rest = line;
        while let Some(open) = rest.find('{') {
            filled.push_str(&rest[..open]);
            rest = &rest[open..];
            let taken = if rest.starts_with("{{") {
                // Everything up to the closing pair is somebody else's.
                let end = rest.find("}}").map_or(2, |close| close + 2);
                filled.push_str(&rest[..end]);
                end
            } else if let Some(name) = name_at(rest) {
                let end = name.len() + 2;
                match date_for(name, today) {
                    Some(date) => filled.push_str(&date),
                    None => {
                        filled.push_str(&rest[..end]);
                        unknown.push(UnknownName {
                            name: name.to_owned(),
                            line: index + 1,
                        });
                    }
                }
                end
            } else {
                filled.push('{');
                1
            };
            rest = &rest[taken..];
        }
        filled.push_str(rest);
    }
    if unknown.is_empty() {
        Ok(filled)
    } else {
        Err(unknown)
    }
}

/// The name in `{name}` at the start of `text`, unless the braces hold
/// something else: `{0}`, `{ x }`, `{a, b}` and `{...}` are ordinary text.
fn name_at(text: &str) -> Option<&str> {
    let name = &text[1..text.find('}')?];
    let is_name = name.starts_with(|letter: char| letter.is_ascii_alphabetic())
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_')
        });
    is_name.then_some(name)
}

/// The text `name` stands for on `today`, or `None` for an unknown name.
fn date_for(name: &str, today: NaiveDate) -> Option<String> {
    let mut parts = name.split('.');
    let head = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    let period = match head {
        "today" => return day_text(Some(today), &rest),
        "yesterday" => {
            return day_text(today.checked_sub_days(Days::new(1)), &rest)
        }
        "tomorrow" => {
            return day_text(today.checked_add_days(Days::new(1)), &rest)
        }
        "this-week" => PeriodId::week_for_date(today),
        "last-week" => PeriodId::week_for_date(today).prev()?,
        "this-quarter" => PeriodId::quarter_for_date(today),
        "last-quarter" => PeriodId::quarter_for_date(today).prev()?,
        "this-year" => PeriodId::year_for_date(today),
        "last-year" => PeriodId::year_for_date(today).prev()?,
        _ => return None,
    };
    match (period, rest.as_slice()) {
        (_, []) => Some(period.to_string()),
        (PeriodId::Week { .. }, [day]) => weekday_text(period, day),
        (PeriodId::Quarter { .. }, [QUARTER_WEEK]) => {
            Some(final_week(period)?.to_string())
        }
        (PeriodId::Quarter { .. }, [QUARTER_WEEK, day]) => {
            weekday_text(final_week(period)?, day)
        }
        _ => None,
    }
}

fn day_text(day: Option<NaiveDate>, rest: &[&str]) -> Option<String> {
    day.filter(|_| rest.is_empty()).map(iso)
}

fn weekday_text(week: PeriodId, name: &str) -> Option<String> {
    let index = WEEKDAYS.iter().position(|day| *day == name)?;
    week.week_dates().get(index).copied().map(iso)
}

fn final_week(quarter: PeriodId) -> Option<PeriodId> {
    quarter.quarter_weeks().last().copied()
}

fn iso(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// Every name a template may use.
fn known_names() -> impl Iterator<Item = String> {
    let days = |head: String| {
        WEEKDAYS.into_iter().map(move |day| format!("{head}.{day}"))
    };
    let plain = DAY_NAMES
        .into_iter()
        .chain(WEEK_NAMES)
        .chain(QUARTER_NAMES)
        .chain(YEAR_NAMES)
        .map(str::to_owned);
    let quarter_weeks =
        QUARTER_NAMES.map(|name| format!("{name}.{QUARTER_WEEK}"));
    let weekdays = WEEK_NAMES
        .map(str::to_owned)
        .into_iter()
        .chain(quarter_weeks.clone())
        .flat_map(days);
    plain.chain(quarter_weeks).chain(weekdays)
}

fn closest_name(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    known_names()
        .filter_map(|known| {
            let distance = bounded_levenshtein(&name, &known, 2)?;
            Some((distance, known))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, known)| known)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("ISO date")
    }

    fn fill(draft: &str, today: &str) -> String {
        fill_dates(draft, day(today)).expect("only known names")
    }

    fn unknown(draft: &str) -> Vec<(String, usize)> {
        fill_dates(draft, day("2026-12-28"))
            .expect_err("an unknown name")
            .into_iter()
            .map(|found| (found.name, found.line))
            .collect()
    }

    /// Monday, December 28, 2026 is the first day of week 53.
    #[test]
    fn every_name_on_one_monday() {
        for (name, date) in [
            ("today", "2026-12-28"),
            ("yesterday", "2026-12-27"),
            ("tomorrow", "2026-12-29"),
            ("this-week", "2026-W53"),
            ("this-week.monday", "2026-12-28"),
            ("this-week.sunday", "2027-01-03"),
            ("last-week", "2026-W52"),
            ("last-week.monday", "2026-12-21"),
            ("last-week.tuesday", "2026-12-22"),
            ("last-week.wednesday", "2026-12-23"),
            ("last-week.thursday", "2026-12-24"),
            ("last-week.friday", "2026-12-25"),
            ("last-week.saturday", "2026-12-26"),
            ("last-week.sunday", "2026-12-27"),
            ("this-quarter", "2026-Q4"),
            ("this-quarter.last-week", "2026-W53"),
            ("this-quarter.last-week.sunday", "2027-01-03"),
            ("last-quarter", "2026-Q3"),
            ("last-quarter.last-week", "2026-W39"),
            ("last-quarter.last-week.monday", "2026-09-21"),
            ("last-quarter.last-week.sunday", "2026-09-27"),
            ("this-year", "2026"),
            ("last-year", "2025"),
        ] {
            assert_eq!(
                fill(&format!("{{{name}}}"), "2026-12-28"),
                date,
                "{name}"
            );
        }
    }

    #[test]
    fn every_known_name_is_a_date() {
        let names: Vec<_> = known_names().collect();
        assert_eq!(names.len(), 9 + 2 + 4 * 7);
        for name in names {
            assert!(date_for(&name, day("2026-12-28")).is_some(), "{name}");
        }
    }

    /// The Sunday of last week is the same day all week long, and
    /// "yesterday" is not.
    #[test]
    fn last_weeks_sunday_holds_from_monday_to_sunday() {
        for today in ["2026-12-28", "2026-12-29", "2027-01-03"] {
            let filled = fill("{last-week.sunday} {last-week}", today);
            assert_eq!(filled, "2026-12-27 2026-W52", "{today}");
        }
        assert_eq!(fill("{yesterday}", "2026-12-29"), "2026-12-28");
    }

    #[test]
    fn week_53_and_new_year_follow_the_iso_calendar() {
        // Week 53 of 2026 runs into January, so its days are still 2026.
        let names = "{today} {this-week} {this-quarter} {this-year}";
        assert_eq!(
            fill(names, "2027-01-01"),
            "2027-01-01 2026-W53 2026-Q4 2026"
        );
        assert_eq!(
            fill(names, "2027-01-04"),
            "2027-01-04 2027-W01 2027-Q1 2027"
        );
        assert_eq!(
            fill(
                "{last-week} {last-week.sunday} {last-quarter} \
                 {last-quarter.last-week} {last-quarter.last-week.sunday} \
                 {last-year}",
                "2027-01-04"
            ),
            "2026-W53 2027-01-03 2026-Q4 2026-W53 2027-01-03 2026"
        );
        // Most years have no week 53.
        assert_eq!(fill("{last-week}", "2026-01-01"), "2025-W52");
        assert_eq!(fill("{last-quarter.last-week}", "2026-01-05"), "2025-W52");
    }

    #[test]
    fn double_braces_survive_byte_for_byte() {
        for text in [
            "{{ bead_id }}",
            "{{today}}",
            "{{ last-week | upper }} and {{nonsense}}",
            "{{ unclosed {",
            "}} {{",
        ] {
            assert_eq!(fill(text, "2026-12-28"), text);
        }
        assert_eq!(
            fill("{today}: {{ today }} {today}", "2026-12-28"),
            "2026-12-28: {{ today }} 2026-12-28"
        );
        // An unclosed pair hides no date on the next line.
        assert_eq!(
            fill("{{ open\n{today} }}", "2026-12-28"),
            "{{ open\n2026-12-28 }}"
        );
    }

    #[test]
    fn braces_that_hold_no_name_are_text() {
        for text in [
            "{0}",
            "{}",
            "{ today }",
            "{a, b}",
            "{...}",
            "{\"a\": 1}",
            "{",
        ] {
            assert_eq!(fill(text, "2026-12-28"), text);
        }
    }

    #[test]
    fn every_other_name_is_unknown_with_its_line() {
        assert_eq!(
            unknown("{today}\nRun {last-wek}\n\n{foo.bar} {Today}"),
            [
                ("last-wek".to_owned(), 2),
                ("foo.bar".to_owned(), 4),
                ("Today".to_owned(), 4),
            ]
        );
        for name in [
            "today.monday",
            "last-year.monday",
            "last-quarter.monday",
            "last-quarter.last-week.someday",
            "last-week.sunday.monday",
            "next-week",
            "last-week.",
        ] {
            assert_eq!(unknown(&format!("{{{name}}}")).len(), 1, "{name}");
        }
    }

    #[test]
    fn a_typo_names_the_date_it_is_closest_to() {
        let message = |name: &str| {
            UnknownName {
                name: name.to_owned(),
                line: 1,
            }
            .message()
        };
        assert_eq!(
            message("last-wek.sunday"),
            "`{last-wek.sunday}` is not a date name; did you mean `{last-week.sunday}`?"
        );
        assert_eq!(
            message("nonsense"),
            "`{nonsense}` is not a date name; single braces are for dates"
        );
    }
}
