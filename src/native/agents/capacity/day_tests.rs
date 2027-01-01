//! Unit tests for `bob agents capacity --day`: reply validation, fleet sums,
//! completeness, and the percent and step rules Mac Capture shares.

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};

use crate::native::{config::AgentMachine, pomodoro_homes::Hue, style::Styler};

use super::{
    day::{
        combine_day, zone_day_bounds, DayBounds, DayMachineStatus, DayOutcome,
        DayStatus,
    },
    gauge::{self, Step},
    model::FailureReason,
    render::render_day_text,
};

const ZONE: &str = "America/New_York";
const DAY: &str = "2026-12-30";

type Answer = Result<Vec<u8>, FailureReason>;

fn machine(name: &str, sleeps: bool) -> AgentMachine {
    AgentMachine {
        name: name.to_owned(),
        hosts: Vec::new(),
        label: name.to_owned(),
        color: Hue::Blue,
        key: None,
        gateway_url: Some(format!("https://{name}.example")),
        capacity_pacing: true,
        sleeps,
    }
}

/// athena and apollo stay up; hypnos sleeps.
fn fleet() -> Vec<AgentMachine> {
    vec![
        machine("athena", false),
        machine("apollo", false),
        machine("hypnos", true),
    ]
}

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("test date")
}

fn ts(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn host(day: &str) -> Option<DayBounds> {
    zone_day_bounds(date(day), ZONE.parse().expect("zone"))
}

/// A finished, fully measured day at `percent` of 10 units.
fn entry(percent: f64) -> Value {
    json!({
        "day": DAY,
        "finished": true,
        "day_seconds": 86400,
        "measured_seconds": 86400,
        "used_unit_seconds": 8640.0 * percent,
        "limit_unit_seconds": 864000,
        "queued": 0,
        "queue_wait_seconds": 0,
    })
}

fn with(mut value: Value, key: &str, field: Value) -> Value {
    value[key] = field;
    value
}

fn reply_in(zone: &str, days: Vec<Value>) -> Answer {
    Ok(serde_json::to_vec(&json!({
        "schema_version": 1,
        "age_seconds": 3.5,
        "timezone": zone,
        "days": days,
    }))
    .expect("serialize"))
}

fn reply(day: Value) -> Answer {
    reply_in(ZONE, vec![day])
}

fn down() -> Answer {
    Err(FailureReason::Unreachable)
}

/// Combine at 03:30 on the day after `DAY`.
fn combine(machines: &[AgentMachine], answers: Vec<Answer>) -> DayOutcome {
    combine_day(
        machines,
        date(DAY),
        answers,
        ts("2026-12-31T08:30:00Z"),
        host(DAY),
    )
}

fn statuses(outcome: &DayOutcome) -> Vec<DayMachineStatus> {
    outcome
        .report
        .machines
        .iter()
        .map(|row| row.status)
        .collect()
}

#[test]
fn matches_the_contract_example() {
    let athena = json!({
        "day": DAY, "finished": true, "day_seconds": 86400,
        "measured_seconds": 85910, "used_unit_seconds": 1420.0,
        "limit_unit_seconds": 2000.0, "queued": 40,
        "queue_wait_seconds": 426000,
    });
    let apollo = json!({
        "day": DAY, "finished": true, "day_seconds": 86400,
        "measured_seconds": 85910, "used_unit_seconds": 305.0,
        "limit_unit_seconds": 500.0, "queued": 4,
        "queue_wait_seconds": 34800,
    });
    let outcome = combine(&fleet(), vec![reply(athena), reply(apollo), down()]);
    assert_eq!(
        serde_json::to_value(&outcome.report).expect("json"),
        json!({
            "ok": true,
            "schema_version": 1,
            "day": DAY,
            "status": "complete",
            "percent": 69,
            "queued": 44,
            "queue_minutes": 7680,
            "without": ["hypnos"],
            "machines": [
                {"name": "athena", "status": "ok", "percent": 71,
                 "measured_share": 0.99, "queued": 40, "queue_minutes": 7100,
                 "note": null},
                {"name": "apollo", "status": "ok", "percent": 61,
                 "measured_share": 0.99, "queued": 4, "queue_minutes": 580,
                 "note": null},
                {"name": "hypnos", "status": "unreachable", "percent": null,
                 "measured_share": null, "queued": null,
                 "queue_minutes": null, "note": "No answer"},
            ],
        })
    );
}

#[test]
fn a_bigger_machine_weighs_more_and_waits_round_once() {
    // Twice the limit, so the fleet is (2 * 90 + 30) / 3 = 70, not 60.
    let big = with(
        with(entry(90.0), "used_unit_seconds", json!(1_555_200.0)),
        "limit_unit_seconds",
        json!(1_728_000),
    );
    let waits = |day: Value| {
        with(
            with(day, "queued", json!(1)),
            "queue_wait_seconds",
            json!(89.0),
        )
    };
    let outcome = combine(
        &fleet()[..2],
        vec![reply(waits(big)), reply(waits(entry(30.0)))],
    );
    assert_eq!(outcome.report.percent, Some(70));
    assert_eq!(outcome.report.queued, Some(2));
    // 178 seconds is 3 minutes; each machine alone rounds to 1.
    assert_eq!(outcome.report.queue_minutes, Some(3));
    assert_eq!(outcome.report.machines[0].queue_minutes, Some(1));
    assert_eq!(outcome.report.machines[1].queue_minutes, Some(1));
}

#[test]
fn three_quarters_of_a_day_is_the_floor_and_short_days_still_count() {
    let measured =
        |seconds: f64| with(entry(50.0), "measured_seconds", json!(seconds));
    let at_floor = combine(
        &fleet(),
        vec![reply(measured(64800.0)), reply(entry(50.0)), down()],
    );
    assert_eq!(at_floor.report.status, DayStatus::Complete);
    assert_eq!(at_floor.report.machines[0].measured_share, Some(0.75));

    let below = combine(
        &fleet(),
        vec![reply(measured(64799.0)), reply(entry(70.0)), down()],
    );
    assert_eq!(below.report.status, DayStatus::Partial);
    assert_eq!(below.report.machines[0].status, DayMachineStatus::Short);
    assert_eq!(below.report.machines[0].measured_share, Some(0.74));
    assert_eq!(below.report.percent, Some(60));
    assert_eq!(below.report.without, vec!["hypnos"]);
}

#[test]
fn a_day_is_partial_until_it_ends_on_this_host() {
    let open = with(entry(50.0), "finished", json!(false));
    let machine_open = combine(&fleet()[..1], vec![reply(open)]);
    assert_eq!(machine_open.report.status, DayStatus::Partial);
    assert_eq!(statuses(&machine_open), vec![DayMachineStatus::Short]);
    assert_eq!(machine_open.report.percent, Some(50));

    // One second before local midnight, whatever the reply claims.
    let early = combine_day(
        &fleet()[..1],
        date(DAY),
        vec![reply(entry(50.0))],
        ts("2026-12-31T04:59:59Z"),
        host(DAY),
    );
    assert_eq!(early.report.status, DayStatus::Partial);
    assert_eq!(statuses(&early), vec![DayMachineStatus::Short]);
}

#[test]
fn only_machines_that_do_not_sleep_are_needed() {
    let sleeper_short = with(entry(10.0), "measured_seconds", json!(60));
    let outcome = combine(
        &fleet(),
        vec![reply(entry(50.0)), reply(entry(50.0)), reply(sleeper_short)],
    );
    assert_eq!(outcome.report.status, DayStatus::Complete);
    assert_eq!(statuses(&outcome)[2], DayMachineStatus::Short);
    assert_eq!(outcome.report.percent, Some(37));
    assert!(outcome.report.without.is_empty());

    let absent_first = combine(
        &fleet(),
        vec![down(), reply(entry(50.0)), reply(entry(50.0))],
    );
    assert_eq!(absent_first.report.status, DayStatus::Partial);
    assert_eq!(absent_first.report.percent, Some(50));
    assert_eq!(absent_first.report.without, vec!["athena"]);
}

#[test]
fn a_reply_without_the_day_is_missing() {
    let other = with(entry(50.0), "day", json!("2026-12-29"));
    let outcome = combine(
        &fleet()[..2],
        vec![reply_in(ZONE, vec![other]), reply(entry(40.0))],
    );
    assert_eq!(statuses(&outcome)[0], DayMachineStatus::Missing);
    assert_eq!(
        outcome.report.machines[0].note.as_deref(),
        Some("No record of this day")
    );
    assert_eq!(outcome.report.status, DayStatus::Partial);
    assert_eq!(outcome.report.percent, Some(40));
    assert_eq!(outcome.report.without, vec!["athena"]);
}

#[test]
fn nothing_usable_is_null_and_never_zero() {
    for machines in [fleet(), Vec::new()] {
        let answers = machines.iter().map(|_| down()).collect();
        let report = combine(&machines, answers).report;
        assert_eq!(report.status, DayStatus::Partial);
        assert_eq!(
            (report.percent, report.queued, report.queue_minutes),
            (None, None, None)
        );
    }
}

#[test]
fn use_over_the_limit_keeps_its_percent() {
    let outcome = combine(&fleet()[..1], vec![reply(entry(104.0))]);
    assert_eq!(outcome.report.percent, Some(104));
    assert_eq!(outcome.report.status, DayStatus::Complete);
}

#[test]
fn untrusted_replies_add_nothing_and_say_why() {
    let cases: Vec<(Answer, &str)> = vec![
        (Err(FailureReason::Http404), "Update SASE on apollo"),
        (
            Err(FailureReason::Http503),
            "SASE's scheduler on apollo is not reporting",
        ),
        (Err(FailureReason::Unreachable), "No answer"),
        (
            Ok(b"nonsense".to_vec()),
            "apollo sent a reply bob cannot read",
        ),
        (
            Ok(br#"{"schema_version":2}"#.to_vec()),
            "apollo sent a capacity schema bob does not know",
        ),
        (
            reply_in("Mars/Olympus", vec![entry(50.0)]),
            "apollo sent a reply bob cannot read",
        ),
        (
            reply_in("Europe/Paris", vec![]),
            "apollo counts days in Europe/Paris, not America/New_York",
        ),
        (
            reply_in(ZONE, vec![entry(50.0), entry(50.0)]),
            "apollo listed a day twice",
        ),
        (
            reply(with(entry(50.0), "measured_seconds", json!(0))),
            "apollo reported impossible coverage",
        ),
        (
            reply(with(entry(50.0), "measured_seconds", json!(86401))),
            "apollo reported impossible coverage",
        ),
        (
            reply(with(entry(50.0), "day_seconds", json!(90000))),
            "apollo reported impossible coverage",
        ),
        (
            reply(with(entry(50.0), "limit_unit_seconds", json!(0))),
            "apollo reported inconsistent totals",
        ),
        (
            reply(with(entry(50.0), "used_unit_seconds", json!(-1))),
            "apollo reported inconsistent totals",
        ),
        (
            reply(with(entry(50.0), "queued", json!(3))),
            "apollo reported inconsistent totals",
        ),
        (
            reply(with(entry(50.0), "queue_wait_seconds", json!(75))),
            "apollo reported inconsistent totals",
        ),
        (
            reply(with(entry(50.0), "queued", json!(null))),
            "apollo sent a reply bob cannot read",
        ),
    ];
    for (answer, note) in cases {
        let outcome = combine(&fleet()[..2], vec![reply(entry(80.0)), answer]);
        let row = &outcome.report.machines[1];
        assert_eq!(row.status, DayMachineStatus::Unreachable, "{note}");
        assert_eq!(row.note.as_deref(), Some(note));
        assert_eq!(
            (
                row.percent,
                row.measured_share,
                row.queued,
                row.queue_minutes
            ),
            (None, None, None, None),
            "{note}"
        );
        assert_eq!(outcome.report.percent, Some(80), "{note}");
        assert_eq!(outcome.report.status, DayStatus::Partial, "{note}");
    }
}

#[test]
fn a_sleeping_machine_cannot_set_the_zone_for_the_others() {
    let machines = vec![
        machine("hypnos", true),
        machine("athena", false),
        machine("apollo", false),
    ];
    let outcome = combine(
        &machines,
        vec![
            reply_in("Europe/Paris", vec![]),
            reply(entry(50.0)),
            reply(entry(50.0)),
        ],
    );
    assert_eq!(outcome.report.status, DayStatus::Complete);
    assert_eq!(statuses(&outcome)[0], DayMachineStatus::Unreachable);
}

#[test]
fn a_host_with_another_day_trusts_no_reply() {
    let outcome = combine_day(
        &fleet()[..2],
        date(DAY),
        vec![reply(entry(50.0)), reply(entry(50.0))],
        ts("2026-12-31T08:30:00Z"),
        zone_day_bounds(date(DAY), chrono_tz::Europe::Paris),
    );
    assert_eq!(outcome.report.status, DayStatus::Partial);
    assert_eq!(outcome.report.percent, None);
    assert_eq!(
        outcome.report.machines[0].note.as_deref(),
        Some("athena counts days in America/New_York, unlike this host")
    );
}

#[test]
fn clock_change_days_are_23_or_25_hours() {
    for (day, seconds) in [("2026-03-08", 82800), ("2026-11-01", 90000)] {
        let record = with(
            with(
                with(entry(50.0), "day", json!(day)),
                "day_seconds",
                json!(seconds),
            ),
            "measured_seconds",
            json!(seconds),
        );
        let outcome = combine_day(
            &fleet()[..1],
            date(day),
            vec![reply(record)],
            ts("2026-12-31T08:30:00Z"),
            host(day),
        );
        assert_eq!(outcome.report.status, DayStatus::Complete, "{day}");
    }
}

#[test]
fn text_is_one_line_for_the_fleet_and_one_for_each_machine() {
    let queued = with(
        with(entry(66.0), "queued", json!(44)),
        "queue_wait_seconds",
        json!(460_800),
    );
    let complete =
        combine(&fleet(), vec![reply(queued), reply(entry(66.0)), down()]);
    let plain = render_day_text(&complete, &fleet(), &Styler::plain());
    assert!(!plain.contains('\u{1b}'), "{plain}");
    assert!(!plain.contains("partial"), "{plain}");
    assert_eq!(plain.lines().count(), 4, "{plain}");
    assert!(plain.contains("66% in use"), "{plain}");
    assert!(plain.contains("44 queued · 2h 55m avg wait"), "{plain}");
    assert!(plain.contains("No answer · sleeps"), "{plain}");

    let partial = combine(&fleet(), vec![down(), reply(entry(66.0)), down()]);
    let colored = render_day_text(&partial, &fleet(), &Styler::colored());
    assert!(
        colored.contains("partial day: athena unreachable"),
        "{colored}"
    );
    assert!(colored.contains("\u{1b}[38;5;208;1m"), "{colored}");
}

#[test]
fn percent_fill_and_step_match_the_client_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/capacity/percent-gauge.json"
    ))
    .expect("fixture JSON");
    let cases = fixture["cases"].as_array().expect("cases");
    let mut steps = std::collections::BTreeSet::new();
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let load = case["used"].as_f64().zip(case["limit"].as_f64());
        let percent =
            load.and_then(|(used, limit)| gauge::whole_percent(used, limit));
        let drawn = load.and_then(|(used, limit)| gauge::gauge(used, limit));
        assert_eq!(percent, case["percent"].as_u64(), "{name}");
        assert_eq!(gauge::display(percent), case["display"], "{name}");
        let Some(drawn) = drawn else {
            assert_eq!(case["gauge"], Value::Null, "{name}");
            continue;
        };
        let json = serde_json::to_value(drawn).expect("gauge");
        assert_eq!(json["step"], case["gauge"]["step"], "{name}");
        // This serde_json build may read a fraction one bit off.
        let fill = case["gauge"]["fill"].as_f64().expect("fill");
        assert!((drawn.fill - fill).abs() < 1e-12, "{name}: {}", drawn.fill);
        assert_colors(case, drawn.step, name);
        steps.insert(case["gauge"]["step"].to_string());
    }
    assert_eq!(steps.len(), 11, "every step and full: {steps:?}");
}

/// `MachineCapacityInk.gauge(dark:)` in Bob Mac Capture.
fn assert_colors(case: &Value, step: Step, name: &str) {
    const FILLS: [&str; 10] = [
        "#FF5F6D", "#FF805F", "#FFA552", "#EBC04F", "#CED44C", "#AADC64",
        "#78DB8D", "#4CD4B0", "#48CCD0", "#65C3ED",
    ];
    const INK: &str = "#1D1D1F";
    const PAPER: &str = "#FFFFFF";
    let colors = |fill: &str, on_fill: &str, opacity: f64, on_track: &str| {
        json!({
            "fill": fill,
            "on_fill": on_fill,
            "track_opacity": opacity,
            "on_track": on_track,
        })
    };
    let (light, dark) = match step {
        Step::Free(step) => {
            let fill = FILLS[usize::from(step)];
            (colors(fill, INK, 0.3, INK), colors(fill, INK, 0.26, PAPER))
        }
        Step::Full => (
            colors("#A22534", PAPER, 1.0, PAPER),
            colors(FILLS[0], INK, 1.0, INK),
        ),
    };
    assert_eq!(case["light"], light, "{name} light");
    assert_eq!(case["dark"], dark, "{name} dark");
}

/// Mac Capture's own color fixture, copied from
/// `Tests/Fixtures/capacity/sase-colors.json`: its dark badge text is the
/// step's chip fill, and a full load stands on the first step's red.
#[test]
fn steps_match_mac_captures_color_fixture() {
    const FILLS: [&str; 10] = [
        "#FF5F6D", "#FF805F", "#FFA552", "#EBC04F", "#CED44C", "#AADC64",
        "#78DB8D", "#4CD4B0", "#48CCD0", "#65C3ED",
    ];
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/capacity/sase-colors.json"
    ))
    .expect("fixture JSON");
    let mut checked = 0;
    for case in &cases {
        if case["tone"] != "room" {
            continue;
        }
        let Some((used, limit)) =
            case["used"].as_f64().zip(case["limit"].as_f64())
        else {
            continue;
        };
        let Some(drawn) = gauge::gauge(used, limit) else {
            continue;
        };
        let (index, expected) = match drawn.step {
            Step::Free(step) => (0, FILLS[usize::from(step)]),
            Step::Full => (1, FILLS[0]),
        };
        assert_eq!(case["dark"][index], expected, "{used}/{limit}");
        checked += 1;
    }
    assert!(checked > 300, "only checked {checked}");
}
