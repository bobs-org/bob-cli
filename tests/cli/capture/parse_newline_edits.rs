//! `capture-parse` `newline_edits` protocol tests.

use super::pomodoro_close::close_worked_vault;
use crate::support::*;
use serde_json::Value;
use std::process::Command;

fn parse_json(text: &str) -> Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(text)
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn parse_stdin(draft: &str) -> Value {
    let output = run_with_stdin(
        bob_command().arg("capture-parse").arg("-f").arg("json"),
        draft,
    );
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn capture_dry_run(
    command: &mut Command,
    vault: &std::path::Path,
    day_file: &std::path::Path,
    now: &str,
    draft: &str,
) -> Value {
    let output = command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", now)
        .output()
        .expect("run capture dry-run");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

#[test]
fn capture_parse_newline_edits_worked_example() {
    let value = parse_json("x=build3 2 athena agent");
    assert_eq!(
        value["newline_edits"],
        serde_json::json!([{
            "rule": "close_log_entry_bullet",
            "caret_min": 23,
            "caret_max": 23,
            "range": {"start": 8, "end": 23},
            "replacement": "\n- 2 athena agent\n- ",
            "cursor": 28
        }])
    );
}

#[test]
fn capture_parse_newline_edits_table_and_shapes() {
    let cases: &[(&str, usize, usize, usize, usize, &str, usize)] = &[
        ("x wired it", 10, 10, 1, 10, "\n- wired it\n- ", 15),
        ("x! * wrapped up", 15, 15, 2, 15, "\n- * wrapped up\n- ", 20),
        ("x wired it =", 12, 12, 1, 12, " =\n- wired it\n- ", 17),
        ("-2 x wired it", 13, 13, 4, 13, "\n- wired it\n- ", 18),
        ("x=build3 x=fix2 2 foo", 21, 21, 15, 21, "\n- 2 foo\n- ", 26),
        ("x foo  ", 5, 7, 1, 7, "\n- foo\n- ", 10),
        (
            "x 1 3 bugs fixed",
            16,
            16,
            1,
            16,
            "\n- 1 3 bugs fixed\n- ",
            21,
        ),
        ("2x wired", 8, 8, 2, 8, "\n- wired\n- ", 13),
        (
            "x2,3 3 fixed the flaky test",
            27,
            27,
            4,
            27,
            "\n- 3 fixed the flaky test\n- ",
            32,
        ),
        (
            "x=read2 * paired with Ana",
            25,
            25,
            7,
            25,
            "\n- * paired with Ana\n- ",
            30,
        ),
        ("x 2", 3, 3, 1, 3, "\n- 2 ", 6),
        ("x *", 3, 3, 1, 3, "\n- * ", 6),
        ("x=build3 2", 10, 10, 8, 10, "\n- 2 ", 13),
    ];
    for &(raw, caret_min, caret_max, start, end, replacement, cursor) in cases {
        let value = parse_json(raw);
        assert_eq!(
            value["newline_edits"],
            serde_json::json!([{
                "rule": "close_log_entry_bullet",
                "caret_min": caret_min,
                "caret_max": caret_max,
                "range": {"start": start, "end": end},
                "replacement": replacement,
                "cursor": cursor
            }]),
            "{raw}"
        );
        let edited = format!("{}{}{}", &raw[..start], replacement, &raw[end..]);
        let reparsed = parse_json(&edited);
        assert!(
            reparsed.get("newline_edits").is_none()
                || reparsed["newline_edits"]
                    .as_array()
                    .is_some_and(|edits| edits.is_empty()),
            "{raw} -> {edited}: still offered an edit"
        );
        assert_eq!(
            reparsed["diagnostics"],
            serde_json::json!([]),
            "{raw} -> {edited}"
        );
    }
}

#[test]
fn capture_parse_newline_edits_bulk_second_item() {
    let raw = "Buy milk\n\nx wired it";
    let value = parse_stdin(raw);
    assert_eq!(
        value["newline_edits"],
        serde_json::json!([{
            "rule": "close_log_entry_bullet",
            "caret_min": 20,
            "caret_max": 20,
            "range": {"start": 11, "end": 20},
            "replacement": "\n- wired it\n- ",
            "cursor": 25
        }])
    );
}

#[test]
fn capture_parse_newline_edits_omitted_when_empty() {
    for raw in [
        "x foo = x",
        "x foo = x bar",
        "x foo\n- bar",
        "x foo\n- ",
        "x2 3 foo",
        "x - foo",
        "x 2 foo [[a#^b]]",
        "x",
        "x=build3",
        "@r:id=x1",
        "Buy milk",
        "Buy milk *",
        "x wired it %t\n\nfoo\n",
    ] {
        let value = if raw.contains('\n') {
            parse_stdin(raw)
        } else {
            parse_json(raw)
        };
        assert!(value.get("newline_edits").is_none(), "{raw}: {}", value);
    }
}

#[test]
fn capture_parse_newline_edits_human_output_unchanged() {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("human")
        .arg("--")
        .arg("x wired it")
        .output()
        .expect("run capture-parse human");
    assert_success(&output);
    let text = stdout(&output);
    assert!(!text.contains("newline_edits"), "{text}");
    assert!(text.contains("close"), "{text}");
}

#[test]
fn capture_inline_and_edited_bullet_dry_run_match() {
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-newline-edits-dr");
    let now = "2026-09-28 09:37:00";
    let inline = capture_dry_run(
        &mut bob_command(),
        &vault,
        &day_file,
        now,
        "x wired the lexer",
    );
    let bullet = capture_dry_run(
        &mut bob_command(),
        &vault,
        &day_file,
        now,
        "x\n- wired the lexer\n- ",
    );
    let mut inline = inline;
    let mut bullet = bullet;
    inline.as_object_mut().expect("object").remove("text");
    bullet.as_object_mut().expect("object").remove("text");
    assert_eq!(inline, bullet);
}
