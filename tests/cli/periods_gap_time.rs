//! Period Gap Time producers agree with the shared Stats day-span engine.

use crate::support::*;
use serde_json::Value;
use std::process::Output;

const NOW: &str = "2026-12-02 12:30:00";

fn vault() -> TempDir {
    let vault = TempDir::new("bob-cli-periods-gap-time");
    write(
        &vault
            .path()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"taskFormat":"dataview","globalFilter":"#task"}"##,
    );
    vault
}

fn write(path: &std::path::Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn write_day(root: &std::path::Path, date: &str, rows: &str) {
    let compact = date.replace('-', "");
    write(
        &root.join(format!("{}/{compact}.md", &date[..4])),
        &format!("# {date}\n\n## Pomodoros\n\n{rows}"),
    );
}

fn fixture() -> (TempDir, std::path::PathBuf) {
    let vault = vault();
    write(
        &vault.path().join("work.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n# Work\n\n## Tasks\n- [ ] #task Build feature ^build\n",
    );
    write(
        &vault.path().join("life.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n# Life\n\n## Tasks\n- [ ] #task #offclock Lunch ^lunch\n",
    );
    write_day(
        vault.path(),
        "2026-11-30",
        "- [x] (**08:00 - 09:00** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
         - [x] (**10:00 - 11:00** [off:: 60m]) — LUNCH\n\t- [[life#^lunch]]\n",
    );
    write_day(
        vault.path(),
        "2026-12-01",
        "- [x] (**08:00 - 08:30** [t:: 30m]) — BUILD\n\t- [[work#^build]]\n",
    );
    write_day(
        vault.path(),
        "2026-12-02",
        "- [x] (**08:00 - 09:00** [t:: 30m]) — BUILD\n\t- [[work#^build]]\n\
         - [x] (**10:00 - 11:00** [off:: 60m]) — LUNCH\n\t- [[life#^lunch]]\n\
         - [x] (**10:30 - 11:30** [t:: 60m]) — BUILD\n\t- [[work#^build]]\n\
         - [-] (**11:45 - 12:00** [t:: 15m]) — CANCELED\n",
    );
    write_day(
        vault.path(),
        "2026-12-03",
        "- [x] (**08:00 - 12:00** [t:: 240m]) — FUTURE PLACEHOLDER\n",
    );
    let config = vault.path().join("bob-config.yml");
    write(
        &config,
        "timezone: America/New_York\ntypes:\n  BUILD: yellow\n  LUNCH: blue\nstats:\n  period_strip:\n    top_roots: 5\n",
    );
    (vault, config)
}

fn run(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Output {
    bob_command()
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob command")
}

fn json(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Value {
    let output = run(vault, config, args);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("valid JSON")
}

fn metric<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|metric| metric["id"] == id)
        .unwrap_or_else(|| panic!("missing {id} metric: {report}"))
}

fn fact<'a>(report: &'a Value, label: &str) -> &'a Value {
    report["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["label"] == label)
        .unwrap_or_else(|| panic!("missing {label} fact: {report}"))
}

#[test]
fn period_gap_time_matches_stats_agenda_pomodoro_and_briefs() {
    let (vault, config) = fixture();

    let stats = json(
        vault.path(),
        &config,
        &[
            "stats",
            "show",
            "gaps",
            "coverage",
            "-r",
            "2026-11-30..2026-12-02",
            "-f",
            "json",
        ],
    );
    let gaps = metric(&stats, "gaps");
    let today_gap = gaps["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["date"] == "2026-12-02")
        .unwrap();
    let coverage = metric(&stats, "coverage");
    let today_coverage = coverage["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["date"] == "2026-12-02")
        .unwrap();
    assert_eq!(today_gap["value"], 60);
    assert_eq!(today_coverage["num"], 150);
    assert_eq!(today_coverage["den"], 210);
    assert_eq!(today_coverage["value"], 7143);
    let stats_span = stats["day_spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|day| day["date"] == "2026-12-02")
        .unwrap();
    assert_eq!(stats_span["as_of"], "2026-12-02T12:30:00-05:00");
    assert_eq!(stats_span["tracked"]["minutes"], 150);
    assert_eq!(stats_span["span"]["minutes"], 210);
    assert_eq!(stats_span["gaps"]["minutes"], 60);
    let worked_segment = stats_span["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|segment| segment["kind"] == "session")
        .unwrap();
    assert!(worked_segment["root"].is_string());
    assert!(worked_segment["type"].is_string());
    assert!(worked_segment["hue"].is_string());
    for lens in ["worked", "off-clock", "total"] {
        let report = json(
            vault.path(),
            &config,
            &[
                "stats",
                "show",
                "gaps",
                "coverage",
                "-r",
                "2026-11-30..2026-12-02",
                "-k",
                lens,
                "-f",
                "json",
            ],
        );
        let gap = metric(&report, "gaps")["points"][2]["value"].clone();
        let coverage =
            metric(&report, "coverage")["points"][2]["value"].clone();
        assert_eq!(gap, 60, "gaps changed under {lens}");
        assert_eq!(coverage, 7143, "coverage changed under {lens}");
    }

    let agenda = json(
        vault.path(),
        &config,
        &["capture-pomodoros", "--tasks", "-f", "json"],
    );
    assert_eq!(agenda["day_span"]["date"], "2026-12-02");
    assert_eq!(agenda["day_span"]["tracked"]["minutes"], 150);
    assert_eq!(agenda["day_span"]["span"]["minutes"], 210);
    assert_eq!(agenda["day_span"]["gaps"]["minutes"], 60);

    let pomodoro = run(vault.path(), &config, &["pomodoro", "-g", "-w", "-l"]);
    assert_success(&pomodoro);
    let token = stdout(&pomodoro);
    assert!(token.contains("[WORKED 90m]"), "{token}");
    assert!(token.contains("[GAPS 60m 71%]"), "{token}");

    let week = json(
        vault.path(),
        &config,
        &["periods", "show", "2026-W49", "-f", "json"],
    );
    let gap_fact = fact(&week, "Gaps");
    assert_eq!(gap_fact["value"], 120);
    assert_eq!(gap_fact["coverage"]["value_bp"], 7143);
    assert_eq!(gap_fact["coverage"]["display"], "71% tracked");
    let when = &week["charts"]["when"];
    assert_eq!(when["kind"], "weave");
    assert_eq!(when["rows"].as_array().unwrap().len(), 7);
    let wed = when["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["date"] == "2026-12-02")
        .unwrap();
    assert_eq!(wed["day_span"], stats_span.clone());
    assert_eq!(wed["day_span"]["coverage_bp"], 7143);
    assert_eq!(when["axis"]["start"], 480);
    assert_eq!(when["axis"]["end"], 840);
    let thu = when["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["date"] == "2026-12-03")
        .unwrap();
    assert_eq!(thu["state"], "future");
    assert_eq!(thu["day_span"], Value::Null);
    assert_eq!(thu["segments"], serde_json::json!([]));
    assert_eq!(thu["display"]["gaps"], "–");

    let quarter = json(
        vault.path(),
        &config,
        &["periods", "show", "2026-Q4", "-f", "json"],
    );
    let quarter_when = &quarter["charts"]["when"]["columns"];
    assert_eq!(quarter_when.as_array().unwrap().len(), 14);
    assert_eq!(quarter_when[13]["id"], "2026-W53");
    assert_eq!(
        quarter_when[13]["gaps"].as_i64().unwrap_or(0)
            + quarter_when[0]["gaps"].as_i64().unwrap_or(0)
            + quarter_when[9]["gaps"].as_i64().unwrap_or(0),
        120
    );
    let year = json(
        vault.path(),
        &config,
        &["periods", "show", "2026", "-f", "json"],
    );
    assert_eq!(
        year["charts"]["when"]["columns"].as_array().unwrap().len(),
        53
    );
    let all = json(
        vault.path(),
        &config,
        &["periods", "show", "all", "-f", "json"],
    );
    assert_eq!(all["charts"]["when"]["columns"][0]["id"], "2026-Q4");
    assert_eq!(all["charts"]["when"]["columns"][0]["gaps"], 120);

    let brief = json(
        vault.path(),
        &config,
        &["periods", "brief", "2026-W49", "-f", "json"],
    );
    assert_eq!(fact(&brief["facts"], "Gaps")["display"], "2h 00m");
    assert_eq!(fact(&brief["facts"], "Coverage")["display"], "71% tracked");
    assert_eq!(brief["facts"]["coverage"], "so far · Mon–Wed");
    let day_brief = json(
        vault.path(),
        &config,
        &["periods", "brief", "2026-12-02", "-f", "json"],
    );
    assert_eq!(fact(&day_brief["facts"], "Gaps")["display"], "1h 00m");
    assert_eq!(
        fact(&day_brief["facts"], "Coverage")["display"],
        "71% tracked"
    );
    assert_eq!(day_brief["facts"]["top_gaps"][0]["start"], "09:00");
    assert_eq!(day_brief["facts"]["top_gaps"][0]["end"], "10:00");
    assert_eq!(day_brief["facts"]["top_gaps"][0]["minutes"], 60);
    assert_eq!(
        day_brief["facts"]["top_gaps"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["display", "end", "minutes", "start"]
    );
    let markdown = run(
        vault.path(),
        &config,
        &["periods", "brief", "2026-12-02", "-f", "md"],
    );
    assert_success(&markdown);
    assert!(stdout(&markdown).contains("Gaps: 1h 00m"));
    assert!(stdout(&markdown).contains("Coverage: 71% tracked"));
    assert!(stdout(&markdown).contains("09:00–10:00 · 1h 00m"));
}

#[test]
fn hidden_gaps_hide_the_fact_hint_and_brief_rows_but_keep_when_data() {
    let (vault, base_config) = fixture();
    let config = vault.path().join("hide-gaps.yml");
    write(
        &config,
        "timezone: America/New_York\ntypes:\n  BUILD: yellow\n  LUNCH: blue\nstats:\n  hide: [gaps]\n  period_strip:\n    top_roots: 5\n",
    );
    let week = json(
        vault.path(),
        &config,
        &["periods", "show", "2026-W49", "-f", "json"],
    );
    assert!(week["facts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|fact| fact["metric"] != "gaps"));
    assert!(week["charts"]["when"]["rows"][2]["day_span"].is_object());
    let period_brief = json(
        vault.path(),
        &config,
        &["periods", "brief", "2026-W49", "-f", "json"],
    );
    assert!(period_brief["facts"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|fact| fact["label"] != "Gaps" && fact["label"] != "Coverage"));
    let day_brief = json(
        vault.path(),
        &config,
        &["periods", "brief", "2026-12-02", "-f", "json"],
    );
    assert!(day_brief["facts"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .all(|fact| fact["label"] != "Gaps" && fact["label"] != "Coverage"));
    assert!(day_brief["facts"].get("top_gaps").is_none());

    // The base config remains usable for stats independently of stats.hide.
    let stats = json(
        vault.path(),
        &base_config,
        &[
            "stats",
            "show",
            "gaps",
            "coverage",
            "-r",
            "2026-11-30..2026-12-02",
            "-f",
            "json",
        ],
    );
    assert_eq!(metric(&stats, "gaps")["points"][2]["value"], 60);

    let hide_coverage = vault.path().join("hide-coverage.yml");
    write(
        &hide_coverage,
        "timezone: America/New_York\ntypes:\n  BUILD: yellow\n  LUNCH: blue\nstats:\n  hide: [coverage]\n  period_strip:\n    top_roots: 5\n",
    );
    let week = json(
        vault.path(),
        &hide_coverage,
        &["periods", "show", "2026-W49", "-f", "json"],
    );
    assert_eq!(fact(&week, "Gaps")["coverage"]["value_bp"], 7143);
    assert_eq!(fact(&week, "Gaps")["coverage"]["display"], "71% tracked");
}

#[test]
fn no_span_is_missing_and_future_rows_do_not_read_timed_placeholders() {
    let vault = vault();
    write_day(vault.path(), "2026-12-01", "");
    write_day(vault.path(), "2026-12-02", "");
    write_day(
        vault.path(),
        "2026-12-03",
        "- [x] (**08:00 - 12:00** [t:: 240m]) — FUTURE PLACEHOLDER\n",
    );
    let config = vault.path().join("bob-config.yml");
    write(
        &config,
        "timezone: America/New_York\nstats:\n  period_strip:\n    top_roots: 5\n",
    );
    let week = json(
        vault.path(),
        &config,
        &["periods", "show", "2026-W49", "-f", "json"],
    );
    let gaps = fact(&week, "Gaps");
    assert!(gaps["value"].is_null());
    assert_eq!(gaps["display"], "–");
    assert!(gaps["coverage"]["value_bp"].is_null());
    assert_eq!(gaps["coverage"]["display"], "–");
    let rows = week["charts"]["when"]["rows"].as_array().unwrap();
    assert_eq!(week["charts"]["when"]["axis"]["start"], 480);
    assert_eq!(week["charts"]["when"]["axis"]["end"], 840);
    let tuesday = rows.iter().find(|row| row["date"] == "2026-12-01").unwrap();
    assert_eq!(tuesday["state"], "none");
    assert!(tuesday["day_span"].is_null());
    assert_eq!(tuesday["display"]["gaps"], "–");
    let wednesday =
        rows.iter().find(|row| row["date"] == "2026-12-02").unwrap();
    assert_eq!(wednesday["state"], "not_started");
    assert!(wednesday["day_span"].is_object());
    assert!(wednesday["day_span"]["span"].is_null());
    assert_eq!(wednesday["segments"], serde_json::json!([]));
    let thursday = rows.iter().find(|row| row["date"] == "2026-12-03").unwrap();
    assert_eq!(thursday["state"], "future");
    assert!(thursday["day_span"].is_null());
    assert!(thursday["display"].get("summary").is_none());
}

#[test]
fn all_time_when_column_uses_metric_points_beyond_the_day_span_cap() {
    use chrono::{Duration, NaiveDate};

    let vault = vault();
    let first = NaiveDate::from_ymd_opt(2026, 9, 28).unwrap();
    for offset in 0..40 {
        let date = first + Duration::days(offset);
        let text = date.format("%Y-%m-%d").to_string();
        write_day(
            vault.path(),
            &text,
            "- [x] (**08:00 - 08:30** [t:: 30m]) — BUILD\n",
        );
    }
    let config = vault.path().join("bob-config.yml");
    write(
        &config,
        "timezone: America/New_York\nstats:\n  period_strip:\n    top_roots: 5\n",
    );
    let all = json(
        vault.path(),
        &config,
        &["periods", "show", "all", "-f", "json"],
    );
    let column = &all["charts"]["when"]["columns"][0];
    assert_eq!(column["tracked"], 1200);
    assert_eq!(column["span"], 1200);
    assert_eq!(column["gaps"], 0);
    assert_eq!(column["display"]["tracked"], "20h 00m");
    assert_eq!(column["display"]["coverage"], "100%");
    assert_eq!(fact(&all, "Gaps")["value"], 0);
}
