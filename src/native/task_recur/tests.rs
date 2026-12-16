//! Golden-vector and Bob-owned-grammar tests for the recurrence engine.
//!
//! Date expectations come from `tests/fixtures/task_recur/rule_vectors.json`
//! (computed by Tasks 8.7.0's own `Recurrence`); shorthand and `describe`
//! expectations are Bob-owned and hand-authored here.

use chrono::NaiveDate;
use serde::Deserialize;

use super::rule::{
    describe, first_on_or_after, next_dates, normalize_rule_text, parse_rule,
    upcoming, RuleError, TaskDates,
};
use super::shorthand::normalize_shorthand;

#[derive(Debug, Deserialize)]
struct Vectors {
    schema_version: u32,
    cases: Vec<VectorCase>,
}

#[derive(Debug, Deserialize)]
struct VectorCase {
    name: String,
    kind: String,
    rule: String,
    start: Option<NaiveDate>,
    scheduled: Option<NaiveDate>,
    due: Option<NaiveDate>,
    gesture: Option<NaiveDate>,
    n: Option<usize>,
    day: Option<NaiveDate>,
    bob_expects: Option<String>,
    expected: Option<VectorDates>,
    expected_runs: Option<Vec<VectorDates>>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
struct VectorDates {
    start: Option<NaiveDate>,
    scheduled: Option<NaiveDate>,
    due: Option<NaiveDate>,
}

impl From<VectorDates> for TaskDates {
    fn from(dates: VectorDates) -> TaskDates {
        TaskDates {
            start: dates.start,
            scheduled: dates.scheduled,
            due: dates.due,
        }
    }
}

fn load_vectors() -> Vectors {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_recur/rule_vectors.json"
    ))
    .expect("rule vectors parse")
}

fn input_dates(case: &VectorCase) -> TaskDates {
    TaskDates {
        start: case.start,
        scheduled: case.scheduled,
        due: case.due,
    }
}

#[test]
fn golden_vectors_match_tasks_8_7_0() {
    let vectors = load_vectors();
    assert_eq!(vectors.schema_version, 1);
    assert!(!vectors.cases.is_empty());
    for case in &vectors.cases {
        let dates = input_dates(case);
        match case.kind.as_str() {
            "next" => {
                let expected = case.expected.expect("next case has expected");
                let rule = parse_rule(&case.rule)
                    .unwrap_or_else(|_| panic!("rule parses: {}", case.name));
                let gesture =
                    case.gesture.expect("next case has a gesture day");
                assert_eq!(
                    next_dates(&rule, &dates, gesture).expect("next dates"),
                    TaskDates::from(expected),
                    "next: {}",
                    case.name
                );
            }
            "upcoming" => {
                let expected =
                    case.expected_runs.as_ref().expect("upcoming runs");
                let rule = parse_rule(&case.rule)
                    .unwrap_or_else(|_| panic!("rule parses: {}", case.name));
                let gesture =
                    case.gesture.expect("upcoming case has a gesture day");
                let count = case.n.expect("upcoming case has n");
                let runs = upcoming(&rule, &dates, gesture, count)
                    .expect("upcoming runs");
                let expected = expected
                    .iter()
                    .map(|dates| TaskDates::from(*dates))
                    .collect::<Vec<_>>();
                assert_eq!(runs, expected, "upcoming: {}", case.name);
            }
            "fast_forward" => {
                let expected =
                    case.expected.expect("fast_forward case has expected");
                let rule = parse_rule(&case.rule)
                    .unwrap_or_else(|_| panic!("rule parses: {}", case.name));
                let day = case.day.expect("fast_forward case has a day");
                assert_eq!(
                    first_on_or_after(&rule, &dates, day)
                        .expect("fast forward"),
                    TaskDates::from(expected),
                    "fast_forward: {}",
                    case.name
                );
            }
            "refusal" => {
                let expects =
                    case.bob_expects.as_deref().expect("refusal expectation");
                match expects {
                    "undated" => {
                        let rule =
                            parse_rule(&case.rule).unwrap_or_else(|_| {
                                panic!("undated rule parses: {}", case.name)
                            });
                        let gesture = case
                            .gesture
                            .expect("refusal case has a gesture day");
                        match next_dates(&rule, &dates, gesture) {
                            Err(RuleError::Undated { rule }) => {
                                assert!(
                                    rule.contains(case.rule.trim()),
                                    "undated names the rule: {}",
                                    case.name
                                );
                            }
                            other => panic!(
                                "undated refusal for {}: {other:?}",
                                case.name
                            ),
                        }
                    }
                    "unsupported" => match parse_rule(&case.rule) {
                        Err(RuleError::Unsupported { text }) => {
                            assert!(
                                text.contains(case.rule.trim()),
                                "unsupported names the rule: {}",
                                case.name
                            );
                        }
                        other => {
                            panic!(
                                "unsupported refusal for {}: {other:?}",
                                case.name
                            )
                        }
                    },
                    unexpected => panic!("unknown refusal: {unexpected}"),
                }
            }
            unknown => panic!("unknown vector kind: {unknown}"),
        }
    }
}

#[test]
fn canonical_text_matches_tasks_spelling() {
    for (input, expected) in [
        ("every day", "every day"),
        ("EVERY 3 WEEKS WHEN DONE", "every 3 weeks when done"),
        ("every Sunday", "every week on Sunday"),
        ("every 28 days", "every 28 days"),
        ("  every   month  on   the  1st  ", "every month on the 1st"),
        (
            "every April and December on the 1st and 24th",
            "every April and December on the 1st and 24th",
        ),
        (
            "every January on the 2nd Monday when done",
            "every January on the 2nd Monday when done",
        ),
    ] {
        assert_eq!(
            normalize_rule_text(input).as_deref(),
            Some(expected),
            "{input}"
        );
    }
    for invalid in [
        "weekly",
        "every",
        "every seven weeks",
        "every 0 days",
        "every week on Funday",
        "every 2 weekdays",
        "every 3 days on Monday",
        "every week on the 1st",
        "every year on Monday",
        "every month",
        "",
        "…",
    ] {
        if invalid == "every month" {
            // `every month` without dates is valid grammar; it refuses only
            // when undated at close time.
            assert!(
                normalize_rule_text(invalid).is_some(),
                "{invalid} is valid grammar"
            );
            continue;
        }
        assert_eq!(normalize_rule_text(invalid), None, "{invalid}");
    }
}

#[test]
fn shorthand_expands_to_canonical_tasks_english() {
    for (input, expected) in [
        ("1d", "every day"),
        ("28d", "every 28 days"),
        ("1w", "every week"),
        ("2w", "every 2 weeks"),
        ("3m", "every 3 months"),
        ("1m", "every month"),
        ("1y", "every year"),
        ("2y", "every 2 years"),
        ("mon", "every week on Monday"),
        ("mon,fri", "every week on Monday, Friday"),
        ("MON,FRI", "every week on Monday, Friday"),
        ("mon, fri", "every week on Monday, Friday"),
        ("tue thu", "every week on Tuesday, Thursday"),
        ("weekdays", "every weekday"),
        ("1st", "every month on the 1st"),
        ("15th", "every month on the 15th"),
        ("2nd", "every month on the 2nd"),
        ("last", "every month on the last"),
        ("28d!", "every 28 days when done"),
        ("1d!", "every day when done"),
        ("mon,fri!", "every week on Monday, Friday when done"),
        ("weekdays!", "every weekday when done"),
        ("1st!", "every month on the 1st when done"),
        ("last!", "every month on the last when done"),
        ("every 3 weeks when done", "every 3 weeks when done"),
        ("EVERY DAY", "every day"),
    ] {
        assert_eq!(
            normalize_shorthand(input).as_deref(),
            Ok(expected),
            "{input}"
        );
    }
    for invalid in ["", "!", "0d", "xd", "32nd", "0th", "foo", "mon, funday"] {
        assert!(normalize_shorthand(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn describe_labels_read_plainly() {
    for (rule, expected) in [
        ("every day", "daily"),
        ("every day when done", "daily · when done"),
        ("every 28 days", "every 28 days"),
        ("every weekday", "weekdays"),
        ("every week", "weekly"),
        ("every 2 weeks", "every 2 weeks"),
        ("every week on Monday", "weekly · Mon"),
        ("every week on Monday, Friday", "weekly · Mon, Fri"),
        ("every 2 weeks on Monday", "every 2 weeks · Mon"),
        ("every month", "monthly"),
        ("every 3 months", "every 3 months"),
        ("every month on the 1st", "monthly · 1st"),
        ("every month on the last", "monthly · last"),
        ("every month on the last Friday", "monthly · last Fri"),
        ("every month on the 2nd Wednesday", "monthly · 2nd Wed"),
        (
            "every 3 months on the 1st Monday",
            "every 3 months · 1st Mon",
        ),
        ("every month on the Tuesday", "monthly · Tuesdays"),
        ("every year", "yearly"),
        ("every 2 years", "every 2 years"),
        ("every January", "yearly · Jan"),
        ("every January on the 15th", "yearly · Jan 15th"),
        ("every January on the 2nd Monday", "yearly · Jan 2nd Mon"),
        (
            "every April and December on the 1st and 24th",
            "yearly · Apr, Dec 1st, 24th",
        ),
        ("every year when done", "yearly · when done"),
    ] {
        let parsed =
            parse_rule(rule).unwrap_or_else(|_| panic!("parses: {rule}"));
        assert_eq!(describe(&parsed), expected, "{rule}");
    }
}

#[test]
fn reference_priority_and_offsets_match_tasks() {
    let rule = parse_rule("every day").expect("parses");
    let gesture = NaiveDate::from_ymd_opt(2026, 10, 30).expect("date");
    let dates = TaskDates {
        start: NaiveDate::from_ymd_opt(2026, 10, 26),
        scheduled: NaiveDate::from_ymd_opt(2026, 10, 28),
        due: NaiveDate::from_ymd_opt(2026, 10, 30),
    };
    // Due wins; start and scheduled keep their day offsets from it.
    assert_eq!(
        next_dates(&rule, &dates, gesture).expect("next"),
        TaskDates {
            start: NaiveDate::from_ymd_opt(2026, 10, 27),
            scheduled: NaiveDate::from_ymd_opt(2026, 10, 29),
            due: NaiveDate::from_ymd_opt(2026, 10, 31),
        }
    );
    let scheduled_only = TaskDates {
        start: None,
        scheduled: NaiveDate::from_ymd_opt(2026, 10, 28),
        due: None,
    };
    assert_eq!(
        next_dates(&rule, &scheduled_only, gesture)
            .expect("next")
            .scheduled,
        NaiveDate::from_ymd_opt(2026, 10, 29)
    );
}
