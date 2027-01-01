//! Percent tallies and the details under them in `bob stats show`,
//! `bob periods show`, and `bob periods brief`.
//!
//! `BOB_UPDATE_GOLDENS=1` rewrites `tests/fixtures/tallies/`, which
//! bob-ledger-tools copies to test both strips.

use crate::stats_numbers::{number, point, Fixture, NOW};
use crate::support::*;
use serde_json::{json, Value};
use std::fs;

const CONFIG: &str = "stats:
  collect:
    host: athena
    sources:
      sase: { command: \"sase {date}\" }
      capacity: { command: \"bob agents capacity -d {date} -f json\" }
  numbers:
    - { id: commits, from: sase, value: /commits }
    - id: capacity
      label: Capacity
      from: capacity
      percent: /percent
      since: 2026-11-30
      detail:
        - { id: agents_queued, label: queued, value: /queued }
        - { id: queue_minutes, label: avg wait, minutes: /queue_minutes, per: agents_queued }
";

fn fixture() -> Fixture {
    let fixture = Fixture::new();
    fixture.config(CONFIG);
    fixture
}

/// A day with this percent, queue count, and wait. `-` leaves one out.
fn day(fixture: &Fixture, day: &str, values: [&str; 3]) {
    let keys = ["capacity", "agents_queued", "queue_minutes"];
    let front: String = keys
        .iter()
        .zip(values)
        .filter(|(_, value)| *value != "-")
        .map(|(key, value)| format!("{key}: {value}\n"))
        .collect();
    fixture.note(day, &format!("commits: 10\n{front}"));
}

fn queued(value: Value, display: &str, quality: &str) -> Value {
    json!({
        "id": "agents_queued", "label": "queued",
        "value": value, "display": display, "quality": quality,
    })
}

fn wait(value: Value, display: &str, quality: &str) -> Value {
    json!({
        "id": "queue_minutes", "label": "avg wait",
        "value": value, "display": display, "quality": quality,
    })
}

#[test]
fn a_week_is_the_mean_of_the_days_it_has() {
    let fixture = fixture();
    let now = "2027-01-03 09:00:00";
    for blank in ["2026-12-29", "2026-12-30", "2026-12-31", "2027-01-01"] {
        day(&fixture, blank, ["-"; 3]);
    }
    day(&fixture, "2026-12-28", ["60", "9", "20"]);
    day(&fixture, "2027-01-02", ["70", "1", "100"]);
    let report =
        fixture.json_at(now, &["periods", "show", "2026-W53", "-f", "json"]);
    let capacity = number(&report, "capacity");
    assert_eq!(capacity["kind"], "percent");
    assert_eq!(capacity["value"], 65);
    assert_eq!(capacity["display"], "65%");
    assert_eq!(capacity["gauge"], json!({ "fill": 0.65, "step": 3 }));
    assert_eq!(capacity["quality"], "partial");
    assert_eq!(capacity["coverage"], json!({ "have": 2, "want": 6 }));
    // Ten agents waited 120 minutes between them. The mean of the two daily
    // averages would be 51.
    assert_eq!(
        capacity["detail"],
        json!([
            queued(json!(10), "10", "partial"),
            wait(json!(12), "12m", "partial"),
        ])
    );
    assert_eq!(capacity["bars"][0]["display"], "60%");
    assert_eq!(capacity["bars"][0]["gauge"]["step"], 3);
    assert_eq!(capacity["bars"][1]["display"], "–");
    assert_eq!(capacity["bars"][1]["value"], Value::Null);
    assert_eq!(capacity["bars"][1]["gauge"], Value::Null);
    // The line is not one of the tallies, and the facts are not touched.
    assert_eq!(report["numbers"].as_array().unwrap().len(), 2);
    assert_eq!(report["facts"].as_array().unwrap().len(), 6);

    let human = fixture.text_at(now, &["periods", "show", "2026-W53"]);
    assert!(
        human.contains(
            "  Capacity  65%  10 queued · 12m avg wait · 2 of 6 days · through Sat Jan 2\n"
        ),
        "{human}"
    );
}

#[test]
fn long_periods_average_days_and_never_their_weeks() {
    let fixture = fixture();
    day(&fixture, "2026-12-14", ["10", "0", "0"]);
    for date in 21..=27 {
        day(&fixture, &format!("2026-12-{date}"), ["80", "0", "0"]);
    }
    let report = fixture.period("2026-Q4");
    let capacity = number(&report, "capacity");
    // (10 + 7 × 80) ÷ 8 is 71.25. The mean of the two weeks is 45.
    assert_eq!(capacity["display"], "71%");
    assert_eq!(capacity["gauge"]["fill"], 0.7125);
    let shown: Vec<&str> = capacity["bars"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|bar| !bar["gauge"].is_null())
        .map(|bar| bar["display"].as_str().unwrap())
        .collect();
    assert_eq!(shown, ["10%", "80%"]);
    let year = fixture.period("2026");
    assert_eq!(number(&year, "capacity")["display"], "71%");
    assert_eq!(number(&year, "capacity")["bars"][3]["display"], "71%");
}

#[test]
fn percents_compare_as_means_in_points() {
    let fixture = fixture();
    let date = |text: &str| text.parse::<chrono::NaiveDate>().unwrap();
    for (start, percent) in [
        ("2026-11-30", "50"),
        ("2026-12-07", "60"),
        ("2026-12-14", "70"),
        ("2026-12-21", "66"),
    ] {
        for each in date(start).iter_days().take(7) {
            day(&fixture, &each.to_string(), [percent, "1", "5"]);
        }
    }
    let report = fixture.period("2026-W52");
    let typical = &number(&report, "capacity")["typical"];
    assert_eq!(typical["value"], 60);
    assert_eq!(typical["display"], "60%");
    assert_eq!(typical["relation"], "above");
    assert_eq!(typical["words"], "6 points above the typical week of 60%");

    for each in date("2026-12-21").iter_days().take(7) {
        day(&fixture, &each.to_string(), ["60", "1", "5"]);
    }
    let report = fixture.period("2026-W52");
    let typical = &number(&report, "capacity")["typical"];
    assert_eq!(typical["relation"], "equal");
    assert!(typical["detail"]
        .as_str()
        .unwrap()
        .ends_with("This week matches it."));
}

#[test]
fn days_carry_the_chip_and_the_line() {
    let fixture = fixture();
    day(&fixture, "2026-12-24", ["66", "44", "7680"]);
    day(&fixture, "2026-12-25", ["0", "0", "0"]);
    day(&fixture, "2026-12-26", ["100", "3", "-"]);
    day(&fixture, "2026-12-27", ["104", "-", "9"]);
    day(&fixture, "2026-12-28", ["-"; 3]);
    day(&fixture, "2026-12-29", ["lots", "2", "5"]);
    day(&fixture, "2026-12-30", ["-"; 3]);
    let range = ["-g", "day", "-r", "2026-12-24..2026-12-31"];
    // The details need not be selected themselves.
    let report = fixture.stats(&[&["capacity"], &range[..]].concat());
    assert_eq!(
        report["numbers"],
        json!([{
            "id": "capacity", "label": "Capacity", "collected": true,
            "kind": "percent",
        }])
    );
    assert_eq!(report["metrics"].as_array().unwrap().len(), 1);
    let on = |day: &str| point(&report, "capacity", day);

    let busy = on("2026-12-24");
    assert_eq!(
        (&busy["value"], &busy["num"], &busy["den"]),
        (&json!(6600), &json!(66), &json!(100))
    );
    assert_eq!(busy["display"], "66%");
    assert_eq!(busy["gauge"], json!({ "fill": 0.66, "step": 3 }));
    assert_eq!(
        busy["detail"],
        json!([
            queued(json!(44), "44", "ok"),
            wait(json!(175), "2h 55m", "ok"),
        ])
    );
    let quiet = on("2026-12-25");
    assert_eq!(quiet["display"], "0%");
    assert_eq!(quiet["gauge"], json!({ "fill": 0.0, "step": 9 }));
    assert_eq!(quiet["detail"], json!([queued(json!(0), "0", "ok")]));
    let full = on("2026-12-26");
    assert_eq!(full["gauge"], json!({ "fill": 1.0, "step": "full" }));
    assert_eq!(full["detail"][1], wait(Value::Null, "–", "missing"));
    let over = on("2026-12-27");
    assert_eq!(over["display"], "104%");
    assert_eq!(over["value"], 10400);
    assert_eq!(over["gauge"]["fill"], 1.0);
    assert_eq!(over["detail"], json!([queued(Value::Null, "–", "missing")]));
    for blank in ["2026-12-28", "2026-12-29", "2026-12-30", "2026-12-31"] {
        let blank = on(blank);
        assert_eq!(blank["display"], "–");
        assert_eq!(blank["gauge"], Value::Null);
        assert!(blank.as_object().unwrap().contains_key("gauge"));
    }
    assert!(on("2026-12-29")["reason"]
        .as_str()
        .unwrap()
        .contains("invalid percent value"));
    assert_eq!(on("2026-12-30")["pending"], true);
    // 0, 66, 100, and 104 came before it.
    assert_eq!(on("2026-12-28")["typical"]["display"], "83%");

    let text = fixture.text_at(
        NOW,
        &["stats", "show", "capacity", "-r", "2026-12-20..2026-12-24"],
    );
    assert!(text.contains("percent, averaged over days"), "{text}");
    assert!(
        text.contains("Thu Dec 24  66%  44 queued - 2h 55m avg wait"),
        "{text}"
    );
}

#[test]
fn grouped_stats_keep_the_chip_and_give_each_day_its_line() {
    let fixture = fixture();
    day(&fixture, "2026-12-21", ["99", "1", "30"]);
    for date in 22..=27 {
        day(&fixture, &format!("2026-12-{date}"), ["100", "1", "30"]);
    }
    let range = ["-g", "week", "-r", "2026-12-21..2026-12-27"];
    let report = fixture.stats(&[&["-a"], &range[..]].concat());
    let metric = |id: &str| {
        report["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|metric| metric["id"] == id)
            .expect("metric")
    };
    let week = point(&report, "capacity", "2026-12-21");
    assert_eq!(week["display"], "99%", "nearly full is not full");
    assert_eq!(week["gauge"]["step"], 0);
    assert!(week.get("detail").is_none(), "a bar has no line");
    assert_eq!(metric("capacity")["summary"]["headline"]["display"], "99%");
    let days = metric("capacity")["daily_points"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    for day in days {
        assert_eq!(day["detail"].as_array().unwrap().len(), 2, "{day}");
        assert!(day["gauge"].is_object());
    }
    // A detail's own metric holds the total under its own name.
    let minutes = metric("queue_minutes");
    assert_eq!(minutes["label"], "Queue minutes");
    assert_eq!(minutes["unit"], "minutes");
    assert_eq!(minutes["summary"]["total"]["display"], "3h 30m");
    assert_eq!(metric("agents_queued")["label"], "Agents queued");
    assert!(!metric("commits").to_string().contains("gauge"));
    assert!(!metric("worked").to_string().contains("gauge"));
}

#[test]
fn a_missing_wait_is_flagged_and_hiding_a_detail_keeps_the_line() {
    let fixture = fixture();
    for date in 21..=27 {
        day(&fixture, &format!("2026-12-{date}"), ["50", "2", "60"]);
    }
    day(&fixture, "2026-12-27", ["50", "100", "-"]);
    fixture.config(
        &CONFIG.replace("stats:\n", "stats:\n  hide: [queue_minutes]\n"),
    );
    let report = fixture.period("2026-W52");
    let capacity = number(&report, "capacity");
    assert_eq!(capacity["quality"], "ok");
    assert_eq!(
        capacity["detail"],
        json!([
            queued(json!(112), "112", "ok"),
            wait(json!(30), "30m", "partial"),
        ])
    );
    let human = fixture.text_at(NOW, &["periods", "show", "2026-W52"]);
    assert!(
        human.contains(
            "  Capacity  50%  112 queued · 30m avg wait (some days missing)"
        ),
        "{human}"
    );
}

#[test]
fn briefs_say_the_percent_and_the_line() {
    let fixture = fixture();
    day(&fixture, "2026-12-30", ["66", "44", "7680"]);
    let brief = |subject: &str| {
        fixture.text_at(NOW, &["periods", "brief", subject, "-f", "md"])
    };
    let words = "Capacity 66% (44 queued; 2h 55m avg wait";
    for (subject, start) in [
        ("2026-12-31", "- Yesterday's tallies (2026-12-30): "),
        ("2026-12-30", "- Tallies: "),
        ("2026-W53", "- Tallies: "),
    ] {
        let text = brief(subject);
        let line = text
            .lines()
            .find(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("{subject}: {text}"));
        assert!(line.contains(words), "{line}");
    }
    day(&fixture, "2026-12-30", ["-"; 3]);
    assert!(brief("2026-12-31").contains("Capacity – (not collected yet)\n"));
}

/// Real reports for the plugin: an open week, a week with a blank day, a
/// complete week, and the days of the Day strip with every state.
#[test]
fn reports_match_the_fixtures_the_plugin_copies() {
    let fixture = fixture();
    for (date, values) in [
        ("2026-12-21", ["60", "9", "20"]),
        ("2026-12-22", ["70", "1", "100"]),
        ("2026-12-23", ["0", "0", "0"]),
        ("2026-12-24", ["100", "12", "600"]),
        ("2026-12-25", ["-", "-", "-"]),
        ("2026-12-26", ["104", "50", "20000"]),
        ("2026-12-27", ["93", "3", "-"]),
        ("2026-12-28", ["66", "0", "0"]),
        ("2026-12-29", ["66", "44", "7680"]),
        ("2026-12-30", ["-", "-", "-"]),
    ] {
        day(&fixture, date, values);
    }
    let start: chrono::NaiveDate = "2026-11-30".parse().unwrap();
    for (index, date) in start.iter_days().take(21).enumerate() {
        let percent = (50 + index).to_string();
        day(&fixture, &date.to_string(), [percent.as_str(), "4", "50"]);
    }
    let period =
        |id: &str| fixture.text_at(NOW, &["periods", "show", id, "-f", "json"]);
    let stats = fixture.text_at(
        NOW,
        &[
            "stats",
            "show",
            "commits",
            "capacity",
            "agents_queued",
            "queue_minutes",
            "-g",
            "day",
            "-r",
            "2026-12-18..2026-12-31",
            "-f",
            "json",
        ],
    );
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tallies");
    for (name, actual) in [
        ("period-complete.json", period("2026-W51")),
        ("period-gap.json", period("2026-W52")),
        ("period-open.json", period("2026-W53")),
        ("stats-days.json", stats),
    ] {
        let value: Value = serde_json::from_str(&actual).unwrap();
        let pretty = serde_json::to_string_pretty(&value).unwrap() + "\n";
        let path = directory.join(name);
        if std::env::var_os("BOB_UPDATE_GOLDENS").is_some() {
            write_file(&path, &pretty);
        }
        let expected = fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(expected, pretty, "{name}: run with BOB_UPDATE_GOLDENS=1");
    }
}
