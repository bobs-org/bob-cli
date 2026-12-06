//! Day-span fill tokens execute through `bob capture`.
//!
//! The engine's unit tests compare each vector's hand-derived `fill` and
//! `open_hint` strings to the serializer. This suite materializes every
//! vector that expects a fill as a fixture vault at its pinned `BOB_NOW`
//! and feeds each of those serializer-verified tokens through
//! `bob capture --dry-run -f json`, so the private engine and the public
//! CLI meet on one fixture. Representative fills are then committed and
//! the written ledger's geometry is recomputed independently.

use crate::support::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const VECTORS: &str = include_str!("../../fixtures/day_span/vectors.json");

/// An untimed placeholder every fixture carries, so a fill that borrowed
/// one would show up as a non-`created` target or a changed line.
const PLACEHOLDER: &str = "- [ ] () — LATER\n";

/// One expected fill: its token and the interval the vector reports for it.
#[derive(Debug, Clone)]
struct ExpectedFill {
    token: String,
    start: i64,
    end: i64,
    open_tail: bool,
}

struct FillVector {
    name: String,
    date: String,
    now: i64,
    body: String,
    span_minutes: i64,
    tracked_minutes: i64,
    gap_minutes: i64,
    fills: Vec<ExpectedFill>,
}

fn minutes(text: &str) -> i64 {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    assert_eq!(digits.len(), 4, "clock {text}");
    digits[..2].parse::<i64>().expect("hour") * 60
        + digits[2..].parse::<i64>().expect("minute")
}

fn hhmm(minutes: i64) -> String {
    format!("{:02}{:02}", minutes / 60, minutes % 60)
}

/// Render one vector row as the ledger line the scan adapter reads back
/// into the same engine row.
fn ledger_line(row: &Value, case: &str) -> String {
    assert_ne!(
        row["canceled"].as_bool(),
        Some(true),
        "{case}: fill vectors use ledger-expressible rows"
    );
    assert_ne!(row["malformed"].as_bool(), Some(true), "{case}");
    let start = row["start"].as_str().expect("row start");
    let end = row["end"].as_str().expect("row end");
    let (from, to) = (minutes(start), minutes(end));
    let length = if to < from {
        to + 1440 - from
    } else {
        to - from
    };
    let clock = match row["clock"].as_str().unwrap_or("worked") {
        "off_clock" => "off",
        _ => "t",
    };
    let checkbox = if row["open"].as_bool().unwrap_or(false) {
        " "
    } else {
        "x"
    };
    let name = row["name"].as_str().expect("row name");
    format!(
        "- [{checkbox}] (**{}-{}** [{clock}:: {length}m]) — {name}\n",
        hhmm(from),
        hhmm(to),
    )
}

fn fill_vectors() -> Vec<FillVector> {
    let file: Value = serde_json::from_str(VECTORS).expect("vectors parse");
    let mut vectors = Vec::new();
    for case in file["cases"].as_array().expect("cases") {
        let expected = &case["expected"];
        let now = case["now"].as_i64().expect("now");
        let mut fills = Vec::new();
        for gap in expected["gap_details"].as_array().expect("gap details") {
            if let Some(token) = gap["fill"].as_str() {
                fills.push(ExpectedFill {
                    token: token.to_string(),
                    start: minutes(gap["start"].as_str().expect("start")),
                    end: minutes(gap["end"].as_str().expect("end")),
                    open_tail: false,
                });
            }
        }
        if let Some(token) = expected["live"]["fill"].as_str() {
            let since = minutes(expected["live"]["since"].as_str().unwrap());
            assert_eq!(
                since + expected["live"]["minutes"].as_i64().unwrap(),
                now,
                "an open gap ends now"
            );
            fills.push(ExpectedFill {
                token: token.to_string(),
                start: since,
                end: now,
                open_tail: true,
            });
        }
        if fills.is_empty() {
            continue;
        }
        let name = case["name"].as_str().expect("name").to_string();
        assert_eq!(case["is_today"], true, "{name}: only today fills");
        let mut body = "## Pomodoros\n".to_string();
        for (index, row) in
            case["rows"].as_array().expect("rows").iter().enumerate()
        {
            assert_eq!(
                row["line"].as_u64(),
                Some(index as u64 + 2),
                "{name}: vector lines match the materialized note"
            );
            body.push_str(&ledger_line(row, &name));
        }
        body.push_str(PLACEHOLDER);
        vectors.push(FillVector {
            name,
            date: case["date"].as_str().expect("date").to_string(),
            now,
            body,
            span_minutes: expected["span"]["minutes"].as_i64().unwrap(),
            tracked_minutes: expected["tracked"]["minutes"].as_i64().unwrap(),
            gap_minutes: expected["gaps"]["minutes"].as_i64().unwrap(),
            fills,
        });
    }
    vectors
}

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    day: PathBuf,
    now: String,
}

fn materialize(vector: &FillVector, label: &str) -> Fixture {
    let temp = TempDir::new(&format!("bob-cli-day-span-fill-{label}"));
    let vault = temp.path().join("vault");
    let (year, compact) = (&vector.date[..4], vector.date.replace('-', ""));
    fs::create_dir_all(vault.join(year)).expect("create vault");
    write_file(
        &vault.join("bob.md"),
        "## Tasks\n\n- [ ] #task First [created::2026-11-01] ^t1\n",
    );
    let day = vault.join(year).join(format!("{compact}.md"));
    write_file(&day, &vector.body);
    let now = format!("{} {}:00", vector.date, {
        let clock = hhmm(vector.now);
        format!("{}:{}", &clock[..2], &clock[2..])
    });
    Fixture {
        _temp: temp,
        vault,
        day,
        now,
    }
}

fn capture(fixture: &Fixture, token: &str, dry_run: bool) -> Value {
    let mut command = bob_command();
    command
        .env("BOB_NOW", &fixture.now)
        .env("BOB_DAY_FILE", &fixture.day)
        .arg("capture")
        .arg("-b")
        .arg(&fixture.vault)
        .arg("-f")
        .arg("json");
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(token).output().expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.insert(path.clone(), fs::read(&path).expect("read"));
            }
        }
    }
    files
}

fn assert_executes(fill: &ExpectedFill, value: &Value, context: &str) {
    let past = &value["pomodoro_past"];
    assert_eq!(
        past["window"],
        serde_json::json!({
            "start": hhmm(fill.start),
            "end": hhmm(fill.end),
            "minutes": fill.end - fill.start,
        }),
        "{context}: {value}"
    );
    assert_eq!(past["target"]["source"], "created", "{context}: fresh row");
    assert_eq!(past["segment"]["kind"], "clock", "{context}");
    assert_eq!(past["segment"]["edge"], "start", "{context}");
    assert_eq!(
        past["segment"]["raw"].as_str(),
        fill.token.strip_prefix("x="),
        "{context}"
    );
}

/// Independent ledger geometry for the written note: closed rows occupy
/// their range, started open rows occupy start → now, and Gap Time is the
/// span minus the union. Returns `(span_start, span_end, tracked, gaps)`.
fn ledger_geometry(note: &str, now: i64) -> (i64, i64, i64, i64) {
    let mut intervals = Vec::new();
    for line in note.lines() {
        let open = line.starts_with("- [ ] (**");
        if !open && !line.starts_with("- [x] (**") {
            continue;
        }
        let range = &line[9..18];
        let (from, to) = (minutes(&range[..4]), minutes(&range[5..]));
        let to = if to < from { to + 1440 } else { to };
        let interval = if open {
            (from, now)
        } else {
            (from, to.min(1440))
        };
        if interval.1 > interval.0 {
            intervals.push(interval);
        }
    }
    intervals.sort_unstable();
    let mut union: Vec<(i64, i64)> = Vec::new();
    for (start, end) in intervals {
        match union.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => union.push((start, end)),
        }
    }
    let span_start = union.first().expect("timed rows").0;
    let span_end = union.last().expect("timed rows").1;
    let tracked: i64 = union.iter().map(|(start, end)| end - start).sum();
    (
        span_start,
        span_end,
        tracked,
        span_end - span_start - tracked,
    )
}

#[test]
fn every_vector_fill_dry_runs_its_reported_interval_without_writing() {
    let vectors = fill_vectors();
    let names: Vec<&str> =
        vectors.iter().map(|vector| vector.name.as_str()).collect();
    for required in [
        "today_gap_with_tail",
        "today_open_tail_13",
        "today_gap_before_running",
        "today_sliver_and_short_tail",
        "today_open_hint_threshold",
    ] {
        assert!(names.contains(&required), "{required} expects fills");
    }
    let mut executed = 0;
    for vector in &vectors {
        let fixture = materialize(vector, &vector.name);
        let before = snapshot(&fixture.vault);
        for fill in &vector.fills {
            let value = capture(&fixture, &fill.token, true);
            assert_executes(fill, &value, &vector.name);
            executed += 1;
        }
        assert_eq!(
            snapshot(&fixture.vault),
            before,
            "{}: dry runs change nothing on disk",
            vector.name
        );
    }
    assert!(executed >= 8, "executed {executed} vector fills");
}

#[test]
fn committed_vector_fills_move_ledger_geometry_by_the_recorded_minutes() {
    let mut committed = 0;
    for vector in fill_vectors() {
        let now = vector.now;
        for (index, fill) in vector.fills.iter().enumerate() {
            let context = format!("{} {}", vector.name, fill.token);
            let fixture =
                materialize(&vector, &format!("{}-{index}", vector.name));
            let before = fs::read_to_string(&fixture.day).expect("before");
            let (start0, end0, tracked0, gaps0) = ledger_geometry(&before, now);
            assert_eq!(
                (end0 - start0, tracked0, gaps0),
                (
                    vector.span_minutes,
                    vector.tracked_minutes,
                    vector.gap_minutes
                ),
                "{context}: the materialized ledger matches the vector"
            );

            let dry = capture(&fixture, &fill.token, true);
            let value = capture(&fixture, &fill.token, false);
            assert_eq!(
                dry["pomodoro_past"]["window"],
                value["pomodoro_past"]["window"],
                "{context}: dry run and write agree"
            );
            assert_executes(fill, &value, &context);

            let after = fs::read_to_string(&fixture.day).expect("after");
            let recorded = fill.end - fill.start;
            assert!(
                after.contains(&format!(
                    "- [x] (**{}-{}** [t:: {recorded}m])\n",
                    hhmm(fill.start),
                    hhmm(fill.end)
                )),
                "{context}: fresh unnamed row\n{after}"
            );
            for line in before.lines() {
                assert!(
                    after.lines().any(|kept| kept == line),
                    "{context}: `{line}` and the placeholder stay\n{after}"
                );
            }
            let pomodoro_after =
                after.split("\n## Gaps\n").next().unwrap_or(after.as_str());
            assert_eq!(
                pomodoro_after.lines().count(),
                before.lines().count() + 1
            );

            let (start1, end1, tracked1, gaps1) = ledger_geometry(&after, now);
            assert_eq!(tracked1, tracked0 + recorded, "{context}: tracked");
            if fill.open_tail {
                assert_eq!(start1, start0, "{context}");
                assert_eq!(end1, now, "{context}: the span now ends now");
                assert_eq!(
                    end1 - start1,
                    end0 - start0 + recorded,
                    "{context}: an open-tail fill extends the span"
                );
                assert_eq!(
                    gaps1, gaps0,
                    "{context}: no internal Gap Time is invented"
                );
            } else {
                assert_eq!((start1, end1), (start0, end0), "{context}: span");
                assert_eq!(
                    gaps1,
                    gaps0 - recorded,
                    "{context}: the gap shrinks by exactly the recording"
                );
            }
            committed += 1;
        }
    }
    assert!(committed >= 8, "committed {committed} vector fills");
}

#[test]
fn a_committed_fill_token_refuses_instead_of_retargeting() {
    let vector = fill_vectors()
        .into_iter()
        .find(|vector| vector.name == "today_gap_with_tail")
        .expect("today_gap_with_tail");
    let fixture = materialize(&vector, "stale-token");
    let gap = vector
        .fills
        .iter()
        .find(|fill| !fill.open_tail)
        .expect("internal gap fill");
    capture(&fixture, &gap.token, false);
    let before = fs::read_to_string(&fixture.day).expect("before");
    let output = bob_command()
        .env("BOB_NOW", &fixture.now)
        .env("BOB_DAY_FILE", &fixture.day)
        .arg("capture")
        .arg("-b")
        .arg(&fixture.vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg(&gap.token)
        .output()
        .expect("run capture");
    assert!(
        !output.status.success(),
        "a filled clock refuses: {}",
        format_output(&output)
    );
    let text = format!("{}{}", stdout(&output), stderr(&output));
    assert!(text.contains("is inside"), "{text}");
    let tail = vector
        .fills
        .iter()
        .find(|fill| fill.open_tail)
        .expect("open tail fill");
    assert!(
        text.contains(&tail.token),
        "offers the remaining fill: {text}"
    );
    assert_eq!(
        fs::read_to_string(&fixture.day).expect("after"),
        before,
        "a refusal writes nothing"
    );
}
