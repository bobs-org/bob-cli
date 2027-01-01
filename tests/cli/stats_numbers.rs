//! Daily tallies in `bob stats show`, `bob periods show`, and
//! `bob periods brief`.
//!
//! The fixed clock is Thursday 2026-12-31, so 2026-W52 (Dec 21–27) is
//! closed and 2026-W53 (Dec 28 – Jan 3) is open.

use crate::support::*;
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::fs;

pub(crate) const NOW: &str = "2026-12-31 09:00:00";
const MONDAY: &str = "2026-12-28 09:00:00";

const COLLECT: &str = "  collect:
    host: athena
    sources:
      sase: { command: \"sase {date}\" }
";
const NUMBERS: &str = "  numbers:
    - { id: plans, from: sase, value: /plans }
    - { id: commits, from: sase, value: /commits }
    - { id: pages_read }
";

/// Daily notes for 2026-11-23 through today. Every finished day starts with
/// 10 commits and 2 plans, and nobody has typed `pages_read`.
pub(crate) struct Fixture {
    temp: TempDir,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let fixture = Self {
            temp: TempDir::new("stats-numbers"),
        };
        write_file(
            &fixture
                .temp
                .path()
                .join("vault/.obsidian/plugins/obsidian-tasks-plugin/data.json"),
            include_str!(
                "../fixtures/stats/vault/.obsidian/plugins/obsidian-tasks-plugin/data.json"
            ),
        );
        for day in date("2026-11-23")
            .iter_days()
            .take_while(|day| *day < date("2026-12-31"))
        {
            fixture.note(&day.to_string(), "commits: 10\nplans: 2\n");
        }
        fixture.note("2026-12-31", "");
        fixture.config(&format!("stats:\n{COLLECT}{NUMBERS}"));
        fixture
    }

    pub(crate) fn note(&self, day: &str, front: &str) {
        write_file(
            &self.note_path(day),
            &format!("---\ntype: \"[[day]]\"\n{front}---\n\n# {day}\n"),
        );
    }

    fn note_path(&self, day: &str) -> std::path::PathBuf {
        self.temp.path().join(format!(
            "vault/{}/{}.md",
            &day[..4],
            day.replace('-', "")
        ))
    }

    pub(crate) fn config(&self, text: &str) {
        write_file(&self.temp.path().join("config.yml"), text);
    }

    pub(crate) fn text_at(&self, now: &str, args: &[&str]) -> String {
        let output = bob_command()
            .args(args)
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("BOB_DIR", self.temp.path().join("vault"))
            .env("BOB_NOW", now)
            .env("HOME", self.temp.path())
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob");
        assert_success(&output);
        stdout(&output)
    }

    pub(crate) fn json_at(&self, now: &str, args: &[&str]) -> Value {
        serde_json::from_str(&self.text_at(now, args)).expect("JSON output")
    }

    pub(crate) fn period(&self, id: &str) -> Value {
        self.json_at(NOW, &["periods", "show", id, "-f", "json"])
    }

    pub(crate) fn stats(&self, args: &[&str]) -> Value {
        self.json_at(NOW, &[&["stats", "show", "-f", "json"], args].concat())
    }
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// The entry for one number in a period report.
pub(crate) fn number<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["numbers"]
        .as_array()
        .expect("numbers list")
        .iter()
        .find(|number| number["id"] == id)
        .expect("number entry")
}

fn bar_total(number: &Value) -> i64 {
    number["bars"]
        .as_array()
        .expect("bars")
        .iter()
        .filter_map(|bar| bar["value"].as_i64())
        .sum()
}

pub(crate) fn point<'a>(
    report: &'a Value,
    metric: &str,
    day: &str,
) -> &'a Value {
    report["metrics"]
        .as_array()
        .expect("metrics")
        .iter()
        .find(|entry| entry["id"] == metric)
        .expect("metric")["points"]
        .as_array()
        .expect("points")
        .iter()
        .find(|point| point["date"] == day)
        .expect("point")
}

#[test]
fn a_closed_week_is_the_sum_of_its_days() {
    let fixture = Fixture::new();
    for (index, day) in date("2026-12-21").iter_days().take(7).enumerate() {
        fixture
            .note(&day.to_string(), &format!("commits: {index}\nplans: 2\n"));
    }
    let report = fixture.period("2026-W52");
    let ids: Vec<&str> = report["numbers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|number| number["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["plans", "commits", "pages_read"], "config order");

    let commits = number(&report, "commits");
    assert_eq!(commits["label"], "Commits");
    assert_eq!(commits["value"], 21);
    assert_eq!(commits["display"], "21");
    assert_eq!(commits["quality"], "ok");
    assert_eq!(commits["coverage"], json!({ "have": 7, "want": 7 }));
    assert_eq!(commits["through"], Value::Null);
    assert_eq!(commits["since"], Value::Null);
    assert!(commits.get("pending").is_none());
    assert_eq!(bar_total(commits), 21);
    // A real zero is a value, not a gap.
    assert_eq!(
        commits["bars"][0],
        json!({
            "id": "2026-12-21",
            "caption": "Mon 21",
            "value": 0,
            "display": "0",
            "quality": "ok",
        })
    );
    // Four complete weeks of 70 came before it.
    assert_eq!(commits["typical"]["value"], 70);
    assert_eq!(commits["typical"]["relation"], "below");
    assert_eq!(
        commits["typical"]["words"],
        "49 below the typical week of 70"
    );
    assert!(commits["typical"]["detail"]
        .as_str()
        .unwrap()
        .contains("4 of 4 weeks complete"));
    assert_eq!(number(&report, "plans")["typical"]["relation"], "equal");

    // The six facts stay as they were.
    let facts: Vec<&str> = report["facts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|fact| fact["metric"].as_str().unwrap())
        .collect();
    assert_eq!(
        facts,
        [
            "worked",
            "reviewed",
            "done",
            "created",
            "review_closed",
            "gaps"
        ]
    );
}

#[test]
fn a_blank_day_shows_in_coverage_and_removes_the_comparison() {
    let fixture = Fixture::new();
    fixture.note("2026-12-23", "plans: 2\n");
    let report = fixture.period("2026-W52");
    let commits = number(&report, "commits");
    assert_eq!(commits["value"], 60);
    assert_eq!(commits["quality"], "partial");
    assert_eq!(commits["coverage"], json!({ "have": 6, "want": 7 }));
    assert_eq!(commits["typical"], Value::Null);
    assert_eq!(commits["bars"][2]["value"], Value::Null);
    assert_eq!(commits["bars"][2]["display"], "–");
    assert_eq!(commits["bars"][2]["quality"], "missing");
    assert!(commits["bars"][2].get("pending").is_none());
    // Another number of the same week is not affected.
    assert_eq!(number(&report, "plans")["quality"], "ok");

    // A day whose note does not exist is a gap too.
    fs::remove_file(fixture.note_path("2026-12-24")).unwrap();
    let report = fixture.period("2026-W52");
    assert_eq!(
        number(&report, "commits")["coverage"],
        json!({ "have": 5, "want": 7 })
    );

    // Nobody typed this one all week: unknown, never zero.
    let pages = number(&report, "pages_read");
    assert_eq!(pages["value"], Value::Null);
    assert_eq!(pages["display"], "–");
    assert_eq!(pages["quality"], "missing");
    assert_eq!(pages["coverage"], json!({ "have": 0, "want": 7 }));

    let human = fixture.text_at(NOW, &["periods", "show", "2026-W52"]);
    assert!(
        human.contains(
            "Tallies\n  Plans       12  6 of 7 days\n  Commits     50  5 of 7 days\n  Pages read   –  0 of 7 days\n"
        ),
        "{human}"
    );
}

#[test]
fn a_week_with_a_gap_is_left_out_of_later_comparisons() {
    let fixture = Fixture::new();
    // W48–W51 came before; spoil all but one of them.
    for day in ["2026-11-25", "2026-12-02", "2026-12-09"] {
        fixture.note(day, "plans: 2\n");
    }
    let report = fixture.period("2026-W52");
    assert_eq!(number(&report, "commits")["coverage"]["have"], 7);
    assert_eq!(number(&report, "commits")["typical"], Value::Null);
    assert_eq!(number(&report, "plans")["typical"]["value"], 14);
}

#[test]
fn an_open_week_names_the_last_day_it_includes() {
    let fixture = Fixture::new();
    fixture.note("2026-12-28", "commits: 10\nplans: 2\npages_read: 5\n");
    fixture.note("2026-12-29", "commits: 10\nplans: 2\npages_read: 6\n");
    // Yesterday's night has not run, and today already has a typed value.
    fixture.note("2026-12-30", "");
    fixture.note("2026-12-31", "pages_read: 50\n");
    let report = fixture.period("2026-W53");
    let commits = number(&report, "commits");
    assert_eq!(commits["value"], 20);
    assert_eq!(commits["quality"], "ok", "a pending day is not a gap");
    assert_eq!(commits["coverage"], json!({ "have": 2, "want": 2 }));
    assert_eq!(commits["through"], "2026-12-29");
    assert_eq!(commits["typical"]["value"], 70);
    assert_eq!(commits["typical"]["relation"], Value::Null);
    let bars = commits["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 7);
    for waiting in [2, 3] {
        assert_eq!(bars[waiting]["pending"], true, "{}", bars[waiting]);
        assert_eq!(bars[waiting]["quality"], "missing");
    }
    for future in [4, 5, 6] {
        assert!(bars[future].get("pending").is_none());
        assert_eq!(bars[future]["quality"], "not_tracked");
        assert_eq!(bars[future]["value"], Value::Null);
    }
    assert_eq!(report["warnings"], json!([]));

    // A hand-typed number never waits, and today is not added up yet.
    let pages = number(&report, "pages_read");
    assert_eq!(pages["value"], 11);
    assert_eq!(pages["coverage"], json!({ "have": 2, "want": 3 }));
    assert_eq!(pages["through"], "2026-12-30");
    assert_eq!(bar_total(pages), 11);
    assert!(!pages.to_string().contains("pending"));

    let human = fixture.text_at(NOW, &["periods", "show", "2026-W53"]);
    assert!(
        human.contains(
            "  Commits     20  through Tue Dec 29 · typical week 70\n"
        ),
        "{human}"
    );
    assert!(
        human.contains("  Pages read  11  2 of 3 days · through Wed Dec 30\n"),
        "{human}"
    );

    fixture.note("2026-12-30", "commits: 4\nplans: 1\n");
    let report = fixture.period("2026-W53");
    assert_eq!(number(&report, "commits")["value"], 24);
    assert_eq!(number(&report, "commits")["through"], "2026-12-30");

    // Yesterday without a note is a gap: no night will fill it.
    fs::remove_file(fixture.note_path("2026-12-30")).unwrap();
    let report = fixture.period("2026-W53");
    assert_eq!(
        number(&report, "commits")["coverage"],
        json!({ "have": 2, "want": 3 })
    );
}

#[test]
fn on_monday_the_new_week_waits_and_the_old_one_says_what_it_has() {
    let fixture = Fixture::new();
    fixture.note("2026-12-27", "");
    fixture.note("2026-12-28", "");
    let show = |id: &str| {
        fixture.json_at(MONDAY, &["periods", "show", id, "-f", "json"])
    };
    let report = show("2026-W53");
    for id in ["commits", "pages_read"] {
        let number = number(&report, id);
        assert_eq!(number["pending"], true, "{number}");
        assert_eq!(number["value"], Value::Null);
        assert_eq!(number["coverage"], json!({ "have": 0, "want": 0 }));
        assert_eq!(number["through"], Value::Null);
        assert_eq!(number["typical"], Value::Null);
    }
    let human = fixture.text_at(MONDAY, &["periods", "show", "2026-W53"]);
    assert!(
        human.contains("  Commits     –  not collected yet\n"),
        "{human}"
    );
    assert!(
        human.contains("  Pages read  –  no finished day yet\n"),
        "{human}"
    );

    // Sunday's night has not run, so last week is not final.
    let report = show("2026-W52");
    let commits = number(&report, "commits");
    assert_eq!(commits["value"], 60);
    assert_eq!(commits["quality"], "ok");
    assert_eq!(commits["coverage"], json!({ "have": 6, "want": 6 }));
    assert_eq!(commits["through"], "2026-12-26");
    assert_eq!(commits["typical"], Value::Null);
    assert!(commits.get("pending").is_none());
}

#[test]
fn tracking_that_began_later_says_since_when() {
    let fixture = Fixture::new();
    fixture.config(&format!(
        "stats:\n{COLLECT}  numbers:
    - {{ id: commits, from: sase, value: /commits, since: 2026-12-23 }}
"
    ));
    let report = fixture.period("2026-W52");
    let commits = number(&report, "commits");
    assert_eq!(commits["since"], "2026-12-23");
    assert_eq!(commits["value"], 50);
    assert_eq!(commits["coverage"], json!({ "have": 5, "want": 5 }));
    assert_eq!(commits["typical"], Value::Null);
    assert_eq!(commits["bars"][0]["quality"], "not_tracked");

    let report = fixture.period("2026-W50");
    let commits = number(&report, "commits");
    assert_eq!(commits["since"], "2026-12-23");
    assert_eq!(commits["value"], Value::Null);
    assert_eq!(commits["quality"], "not_tracked");
    assert_eq!(commits["coverage"], json!({ "have": 0, "want": 0 }));
    assert!(commits.get("pending").is_none());
    let human = fixture.text_at(NOW, &["periods", "show", "2026-W50"]);
    assert!(
        human.contains("  Commits  –  tracked since Dec 23, 2026\n"),
        "{human}"
    );
}

#[test]
fn long_periods_use_their_own_children_as_bars() {
    let fixture = Fixture::new();
    fixture.note("2026-12-30", "commits: 10\nplans: 2\n");
    let bars = |id: &str| {
        let report = fixture.period(id);
        let commits = number(&report, "commits").clone();
        // Nov 23 through Dec 30.
        assert_eq!(commits["value"], 380, "{id}");
        assert_eq!(bar_total(&commits), 380, "{id}");
        commits["bars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bar| bar["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        bars("2026"),
        ["2026-Q1", "2026-Q2", "2026-Q3", "2026-Q4"],
        "a year's bars are its quarters, not its weeks"
    );
    let weeks = bars("2026-Q4");
    assert_eq!(weeks.len(), 14);
    assert_eq!(weeks[13], "2026-W53");
    assert_eq!(bars("all"), ["2026"]);
}

#[test]
fn an_empty_list_leaves_every_report_unchanged() {
    let fixture = Fixture::new();
    let commands: [&[&str]; 6] = [
        &["stats", "show", "-a", "-f", "json"],
        &["periods", "show", "2026-W52", "-f", "json"],
        &["periods", "show", "2026-W53", "-f", "json"],
        &["periods", "show", "2026-W52"],
        &["periods", "brief", "2026-W52", "-f", "json"],
        &["periods", "brief", "2026-12-30", "-f", "md"],
    ];
    let outputs = |config: &str| {
        fixture.config(config);
        commands.map(|args| fixture.text_at(NOW, args))
    };
    let absent = outputs("stats:\n  range: 4w\n");
    for output in &absent {
        assert!(!output.to_lowercase().contains("\"numbers\""), "{output}");
        assert!(!output.contains("\"pending\":true"), "{output}");
        assert!(!output.contains("Tallies"), "{output}");
    }
    assert_eq!(absent, outputs("stats:\n  range: 4w\n  numbers: []\n"));
}

#[test]
fn hidden_numbers_and_future_periods_list_nothing() {
    let fixture = Fixture::new();
    assert!(fixture.period("2027-W02").get("numbers").is_none());
    fixture.config(&format!(
        "stats:\n  hide: [commits, pages_read]\n{COLLECT}{NUMBERS}"
    ));
    let report = fixture.period("2026-W52");
    assert_eq!(report["numbers"].as_array().unwrap().len(), 1);
    assert_eq!(report["numbers"][0]["id"], "plans");
}

#[test]
fn stats_lists_its_numbers_and_marks_only_recent_blanks_pending() {
    let fixture = Fixture::new();
    fixture.note("2026-12-29", "");
    fixture.note("2026-12-30", "");
    fixture.note("2026-12-28", "commits: many\nplans: 2\n");
    let range = ["-r", "2026-12-24..2026-12-31"];
    let report = fixture.stats(&[&["-a"], &range[..]].concat());
    assert_eq!(
        report["numbers"],
        json!([
            { "id": "plans", "label": "Plans", "collected": true },
            { "id": "commits", "label": "Commits", "collected": true },
            { "id": "pages_read", "label": "Pages read", "collected": false },
        ])
    );
    for day in ["2026-12-30", "2026-12-31"] {
        let point = point(&report, "commits", day);
        assert_eq!(point["quality"], "missing");
        assert_eq!(point["reason"], "not collected yet");
        assert_eq!(point["pending"], true);
    }
    let older = point(&report, "commits", "2026-12-29");
    assert_eq!(older["reason"], "not collected");
    assert!(older.get("pending").is_none());
    let invalid = point(&report, "commits", "2026-12-28");
    assert!(invalid["reason"].as_str().unwrap().contains("many"));
    assert!(point(&report, "commits", "2026-12-27")
        .get("pending")
        .is_none());
    for day in ["2026-12-29", "2026-12-30", "2026-12-31"] {
        assert!(
            point(&report, "pages_read", day).get("pending").is_none(),
            "hand-typed numbers never wait"
        );
    }
    assert_eq!(report["warnings"], json!([]));

    // Only the numbers this report carries are listed.
    let report = fixture.stats(&["done", "commits"]);
    assert_eq!(report["numbers"].as_array().unwrap().len(), 1);
    assert_eq!(report["numbers"][0]["id"], "commits");
    assert!(fixture.stats(&["done"]).get("numbers").is_none());
}

#[test]
fn a_pending_day_does_not_make_a_week_bucket_look_incomplete() {
    let fixture = Fixture::new();
    fixture.note("2026-12-30", "");
    let args = ["commits", "-g", "week", "-r", "2026-12-21..2026-12-31"];
    let report = fixture.stats(&args);
    let week = point(&report, "commits", "2026-12-28");
    assert_eq!(week["value"], 20);
    assert_eq!(week["quality"], "ok");
    fixture.note("2026-12-29", "");
    let report = fixture.stats(&args);
    let week = point(&report, "commits", "2026-12-28");
    assert_eq!(week["value"], 10);
    assert_eq!(week["quality"], "partial");
    assert_eq!(week["reason"], "incomplete data on 1 of 2 days");
}

#[test]
fn briefs_carry_the_numbers_with_their_gaps() {
    let fixture = Fixture::new();
    fixture.note("2026-12-23", "plans: 2\n");
    let brief = |subject: &str| {
        let json =
            fixture.json_at(NOW, &["periods", "brief", subject, "-f", "json"]);
        let text =
            fixture.text_at(NOW, &["periods", "brief", subject, "-f", "md"]);
        assert_eq!(json["brief_version"], "brief v3");
        (json["facts"]["numbers"].clone(), text)
    };

    let (numbers, text) = brief("2026-W52");
    assert_eq!(numbers["label"], "Numbers");
    assert_eq!(
        numbers["rows"][1],
        json!({
            "label": "Commits",
            "display": "60",
            "notes": ["6 of 7 days"],
        })
    );
    assert!(
        text.contains(
            "\n- Tallies: Plans 14 (the same as the typical week of 14) · Commits 60 (6 of 7 days) · Pages read – (0 of 7 days)\n"
        ),
        "{text}"
    );

    let (numbers, text) = brief("2026-12-22");
    assert_eq!(numbers["date"], "2026-12-22");
    assert!(
        text.contains("\n- Tallies: Plans 2 · Commits 10 · Pages read – ("),
        "{text}"
    );
    let (_, text) = brief("2026-12-23");
    assert!(text.contains(" · Commits – (not collected) · "), "{text}");

    // Today has no numbers of its own yet.
    let (numbers, text) = brief("2026-12-31");
    assert_eq!(numbers["date"], "2026-12-30");
    assert!(
        text.contains(
            "\n- Yesterday's tallies (2026-12-30): Plans 2 · Commits 10 · "
        ),
        "{text}"
    );
    fixture.note("2026-12-30", "");
    let (_, text) = brief("2026-12-31");
    assert!(
        text.contains(
            "Plans – (not collected yet) · Commits – (not collected yet)"
        ),
        "{text}"
    );

    // Before tracking began there is nothing to say.
    fixture.config(&format!(
        "stats:\n{COLLECT}  numbers:
    - {{ id: commits, from: sase, value: /commits, since: 2026-12-28 }}
"
    ));
    assert_eq!(brief("2026-12-22").0, Value::Null);
    assert_eq!(brief("2026-W51").0, Value::Null);
}
