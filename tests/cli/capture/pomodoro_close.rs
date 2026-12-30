//! Pomodoro close execution and close helpers.

use crate::support::*;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

pub(crate) fn close_worked_vault(name: &str) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_toggle_task_settings(&vault);
    // Close-selection fixtures are unrelated to empty gap bullets; the
    // 25-minute 08:55–09:20 gap would otherwise rewrite every exact
    // day-file snapshot.
    write_file(&vault.join("bob.yml"), "gaps:\n  track_empty: false\n");
    write_file(
        &day_file,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE\n",
            "\t- [[bob#^capture-stop]]\n",
            "\t\t- Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- Wrote the plan\n",
            "\t- [[bob#^web-capture]]#\n",
            "\t- ~~[[sase#^axe-restart]]~~\n",
            "\t\t- Restarted axe\n",
            "\t- quick note\n",
            "- [ ] () — SASE\n",
            "\t- [[sase#^recovery-panel]]\n",
        ),
    );
    write_file(
        &vault.join("bob.md"),
        concat!(
            "## Tasks\n",
            "\n",
            "- [*] #task Add support for `x` syntax! [created::2026-09-26] ^capture-stop\n",
            "- [*] #task Add capture support for web URLs! [created::2026-09-21] ^web-capture\n",
            "- [ ] #task Plain ready task [created::2026-09-20] ^ready\n",
        ),
    );
    write_file(
        &vault.join("sase.md"),
        concat!(
            "## Tasks\n",
            "\n",
            "- [x] #task Restart axe [created::2026-09-27] [completion:: 2026-09-28] ^axe-restart\n",
            "  - \u{1F6E0}\u{FE0F} **WORK LOG**\n",
            "    - _2026-09-27_ — Diagnosed the hang\n",
            "- [ ] #task Recovery panel [created::2026-09-25] ^recovery-panel\n",
        ),
    );
    (temp, vault, day_file)
}

pub(crate) fn run_close_json(
    vault: &Path,
    day_file: &Path,
    now: &str,
    args: &[&str],
) -> serde_json::Value {
    run_close_json_flags(vault, day_file, now, &[], args)
}

pub(crate) fn run_close_json_flags(
    vault: &Path,
    day_file: &Path,
    now: &str,
    flags: &[&str],
    args: &[&str],
) -> serde_json::Value {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .args(flags)
        .arg("--")
        .args(args)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", now)
        .env("BOB_CONFIG_FILE", vault.join("bob.yml"))
        .output()
        .expect("run close capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("close json")
}

pub(crate) fn run_close_expect_error(
    vault: &Path,
    day_file: &Path,
    now: &str,
    args: &[&str],
) -> String {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .args(args)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", now)
        .env("BOB_CONFIG_FILE", vault.join("bob.yml"))
        .output()
        .expect("run close capture");
    assert!(
        !output.status.success(),
        "expected failure:\n{}",
        format_output(&output)
    );
    stdout(&output).trim().to_string()
}

#[test]
fn capture_pomodoro_close_worked_example() {
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-worked");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["ok"], true);
    assert_eq!(json["kind"], "pomodoro_close");
    assert_eq!(json["routed"], false);
    assert_eq!(json["route_label"], "");
    assert_eq!(json["relative_target"], "2026/20260928.md");
    assert_eq!(json["text"], "x");
    assert_eq!(json["placement"], "closed");
    assert_eq!(
        json["task_line"],
        "- [x] (**0920-0940** [t:: 20m]) — CAPTURE"
    );
    assert_eq!(json["pomodoro_close"]["entry_line"], json["task_line"]);
    assert_eq!(json["pomodoro_name"], "CAPTURE");
    assert_eq!(json["created"], "2026-09-28");
    assert!(json["scheduled"].is_null());
    assert!(json["route"].is_null());
    let close = &json["pomodoro_close"];
    // Full `pomodoro_close` object, byte for byte.
    assert_eq!(
        close,
        &serde_json::json!({
            "raw": "x",
            "in_progress": null,
            "complete": [],
            "task_links": [
                {
                    "index": 1,
                    "ledger_line": 6,
                    "block_link": "[[bob#^capture-stop]]",
                    "block_id": "capture-stop",
                    "marker": "plain",
                    "outcome": "in_progress",
                    "source": "ledger"
                },
                {
                    "index": 2,
                    "ledger_line": 10,
                    "block_link": "[[bob#^web-capture]]",
                    "block_id": "web-capture",
                    "marker": "deferred",
                    "outcome": "deferred",
                    "source": "ledger"
                }
            ],
            "pomodoro_line": 5,
            "pomodoro_name": "CAPTURE",
            "closed_name": "CAPTURE",
            "day_relative": "2026/20260928.md",
            "entry_line": "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "planned": {
                "start": "0920", "end": "0950",
                "duration_minutes": 30, "time_range": "0920-0950"
            },
            "closed": {
                "start": "0920", "end": "0940",
                "duration_minutes": 20, "time_range": "0920-0940"
            },
            "closed_at": "0937",
            "remaining_minutes": 13,
            "decremented_minutes": 10,
            "tasks": [
                {
                    "role": "worked",
                    "block_link": "[[bob#^capture-stop]]",
                    "ledger_line": 6,
                    "index": 1,
                    "resolved": true,
                    "relative_target": "bob.md",
                    "block_id": "capture-stop",
                    "text": "Add support for `x` syntax!",
                    "previous_status_symbol": "*",
                    "previous_status_name": "Next",
                    "status_symbol": "/",
                    "status_name": "In Progress",
                    "status_changed": true,
                    "carried": true,
                    "work_log": [
                        "*2026-09-28 09:37* — Designed the `x` grammar",
                        "*2026-09-28 09:37* — Wrote the plan"
                    ],
                    "work_log_created": true,
                    "warning": null
                },
                {
                    "role": "deferred",
                    "block_link": "[[bob#^web-capture]]",
                    "ledger_line": 10,
                    "index": 2,
                    "resolved": true,
                    "relative_target": "bob.md",
                    "block_id": "web-capture",
                    "text": "Add capture support for web URLs!",
                    "previous_status_symbol": "*",
                    "previous_status_name": "Next",
                    "status_symbol": "*",
                    "status_name": "Next",
                    "status_changed": false,
                    "carried": true,
                    "work_log": [],
                    "work_log_created": false,
                    "warning": null
                },
                {
                    "role": "struck",
                    "block_link": "[[sase#^axe-restart]]",
                    "ledger_line": 11,
                    "index": null,
                    "resolved": true,
                    "relative_target": "sase.md",
                    "block_id": "axe-restart",
                    "text": "Restart axe",
                    "previous_status_symbol": "x",
                    "previous_status_name": "Done",
                    "status_symbol": "x",
                    "status_name": "Done",
                    "status_changed": false,
                    "carried": false,
                    "work_log": ["*2026-09-28 09:37* — Restarted axe"],
                    "work_log_created": true,
                    "warning": null
                }
            ],
            "carried": [
                {"kind": "worked", "text": "[[bob#^capture-stop]]"},
                {"kind": "deferred", "text": "[[bob#^web-capture]]"}
            ],
            "notes": ["quick note"],
            "next_pomodoro": {
                "line": 13, "name": "CAPTURE",
                "time_range": null, "created": true
            },
            "unblocked": [],
            "keep_moving": [],
            "still_blocked": [],
            "unblocked_check": "checked"
        })
    );
    // Ledger post-image, byte for byte.
    let day_after = fs::read_to_string(&day_file).expect("read day");
    assert_eq!(
        day_after,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "\t\t- Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- Wrote the plan\n",
            "\t- ~~[[sase#^axe-restart]]~~\n",
            "\t\t- Restarted axe\n",
            "\t- quick note\n",
            "- [ ] () — CAPTURE\n",
            "\t- [[bob#^capture-stop]]\n",
            "\t- [[bob#^web-capture]]\n",
            "- [ ] () — SASE\n",
            "\t- [[sase#^recovery-panel]]\n",
        )
    );
    // Task notes, byte for byte.
    let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
    assert_eq!(
        bob_after,
        concat!(
            "## Tasks\n",
            "\n",
            "- [/] #task Add support for `x` syntax! [fresh:: 2026-09-28] [created::2026-09-26] ^capture-stop\n",
            "\t- \u{1F6E0}\u{FE0F} **WORK LOG**\n",
            "\t\t- *2026-09-28 09:37* — Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- *2026-09-28 09:37* — Wrote the plan\n",
            "- [*] #task Add capture support for web URLs! [created::2026-09-21] ^web-capture\n",
            "- [ ] #task Plain ready task [created::2026-09-20] ^ready\n",
        )
    );
    let sase_after = fs::read_to_string(vault.join("sase.md")).expect("sase");
    assert_eq!(
        sase_after,
        concat!(
            "## Tasks\n",
            "\n",
            "- [x] #task Restart axe [created::2026-09-27] [completion:: 2026-09-28] ^axe-restart\n",
            "  - \u{1F6E0}\u{FE0F} **WORK LOG**\n",
            "    - *2026-09-28 09:37* — Restarted axe\n",
            "    - _2026-09-27_ — Diagnosed the hang\n",
            "- [ ] #task Recovery panel [created::2026-09-25] ^recovery-panel\n",
        )
    );

    // 09:49 leaves the range untouched (less than 5 minutes remain).
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-no-decrement");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:49:00", &["x"]);
    assert_eq!(json["pomodoro_close"]["closed"]["end"], "0950");
    assert_eq!(json["pomodoro_close"]["decremented_minutes"], 0);
    assert_eq!(
        json["task_line"],
        "- [x] (**0920-0950** [t:: 30m]) — CAPTURE"
    );
    assert_eq!(json["pomodoro_close"]["remaining_minutes"], 1);
    let day_after = fs::read_to_string(&day_file).expect("read day");
    assert_eq!(
        day_after,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "- [x] (**0920-0950** [t:: 30m]) — CAPTURE\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "\t\t- Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- Wrote the plan\n",
            "\t- ~~[[sase#^axe-restart]]~~\n",
            "\t\t- Restarted axe\n",
            "\t- quick note\n",
            "- [ ] () — CAPTURE\n",
            "\t- [[bob#^capture-stop]]\n",
            "\t- [[bob#^web-capture]]\n",
            "- [ ] () — SASE\n",
            "\t- [[sase#^recovery-panel]]\n",
        )
    );

    // Human output names the session, the range change, and the next entry.
    // Dry-run first so the human close below still has a running session.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-human");
    let dry = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg("x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("dry human");
    assert_success(&dry);
    assert!(stdout(&dry).contains("would close"));
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("human close");
    assert_success(&output);
    let out = stdout(&output);
    assert_text_order(
        &out,
        &[
            "closed CAPTURE 0920-0950",
            "0920-0940",
            "2026/20260928.md line 5",
            "next: CAPTURE",
        ],
    );
    // Task rows print the locator once with the Work Log count.
    assert!(out.contains("bob.md ^capture-stop +2 Work Log"), "{out}");
    assert!(out.contains("bob.md ^web-capture"), "{out}");
    assert!(out.contains("sase.md ^axe-restart +1 Work Log"), "{out}");
    assert!(!out.contains("note ^capture-stop"), "{out}");
    assert_stdout_has_no_ansi(&output);

    // Link forms name the day file in the header, not the route note.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-human-link");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("^bob:ready=x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("human link close");
    assert_success(&output);
    let out = stdout(&output);
    assert!(out.contains("2026/20260928.md line 5"), "{out}");
    assert!(!out.contains("bob.md line 5"), "{out}");
    assert!(out.contains("bob.md ^ready"), "{out}");
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_pomodoro_close_work_log_uses_close_write_instant() {
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-write-instant");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("x\n- 1 wired the lexer")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-29 00:10:00")
        .output()
        .expect("close across midnight");
    assert_success(&output);

    let expected = "*2026-09-29 00:10* — wired the lexer";
    let human = stdout(&output);
    assert!(human.contains(expected), "{human}");
    let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
    assert!(bob_after.contains(expected), "{bob_after}");
}

#[test]
fn capture_pomodoro_close_diagnostics() {
    // Missing day file.
    let temp = TempDir::new("bob-cli-close-missing-day");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_toggle_task_settings(&vault);
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(
        error.contains("today's daily note `2026/20260928.md` does not exist"),
        "{error}"
    );

    // Missing section.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-no-section");
    write_file(&day_file, "# 2026-09-28\n");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(error.contains("has no Pomodoros section"), "{error}");

    // None running with a next placeholder.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-none-running");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] () — CAPTURE\n  - [[bob#^capture-stop]]\n",
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(error.contains("has no open timed entry"), "{error}");
    assert!(error.contains("next up is CAPTURE at line"), "{error}");
    assert!(error.contains("(start it with `=`)"), "{error}");
    // Link forms point at the start syntax.
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:capture-stop=x"],
    );
    assert!(
        error.contains("to start a session with this task instead"),
        "{error}"
    );

    // Multiple open timed entries.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-multiple");
    let contents = fs::read_to_string(&day_file).expect("read");
    write_file(
        &day_file,
        &contents.replace(
            "- [ ] () — SASE",
            "- [ ] (**1000-1030** [t:: 30m]) — SASE",
        ),
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(error.contains("multiple open timed Pomodoros"), "{error}");

    // Near misses and conflicts.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-near-miss");
    // An inline entry is valid: dry-run closes with the entry.
    let output = bob_command()
        .arg("capture")
        .arg("--dry-run")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x more")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("inline dry run");
    assert_success(&output);
    // An unnumbered bullet logs to the first worked task (link 1 is
    // plain, link 2 is deferred): dry-run reports the resolved index.
    let output = bob_command()
        .arg("capture")
        .arg("--dry-run")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x\n- detail")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("positional dry run");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("close json");
    assert_eq!(json["pomodoro_close"]["log"][0]["index"], 1);
    assert_eq!(json["pomodoro_close"]["log"][0]["text"], "detail");
    // A mixed list still reports the missing-number error.
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x\n- 1 ok\n- detail"],
    );
    assert!(error.contains("start each Work Log bullet"), "{error}");
    // `%s2` stays literal entry text on the close line, so a real child
    // line (`x` newline `%s2`) still fails as an invalid child.
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x\ns:2")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("close with child");
    assert!(!output.status.success());
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:ready#capture=x"],
    );
    assert!(error.contains("remove `#capture`"), "{error}");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["Text @bob:draft=x %s2"],
    );
    assert!(error.contains("cannot be combined with `%s`"), "{error}");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--route")
        .arg("bob")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("forced");
    assert!(!output.status.success());
    assert!(
        stdout(&output).contains("cannot be combined with --route"),
        "{}",
        stdout(&output)
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["Do @bob:new+=x"],
    );
    assert!(error.contains("is retired"), "{error}");

    // @@ never turns a close into a task.
    let output = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00"),
        "@@bob\nx\n",
    );
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    assert_eq!(json["kind"], "pomodoro_close");

    // A dangling separator is rejected as incomplete, never closed.
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x1,"],
    );
    assert!(
        error.contains("is incomplete: type a task number"),
        "{error}"
    );

    // Prose lookalikes stay prose, including a capitalized `X`: only the
    // lowercase `x` closes. `=3` is a start, not a task, and is covered by
    // the start tests below.
    for (input, kind) in [
        ("Plan x", "task"),
        ("xx", "task"),
        ("xa", "task"),
        ("x-ray", "task"),
        ("X", "task"),
        ("X2", "task"),
        ("X post about the launch", "task"),
    ] {
        let output = bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .arg("--dry-run")
            .arg("--")
            .arg(input)
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00")
            .output()
            .expect("prose");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("json");
        assert_eq!(json["kind"], kind, "{input}");
    }
    // None running without a placeholder names no next session.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-none-at-all");
    write_file(
        &day_file,
        "## Pomodoros\n\n- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(error.contains("has no open timed entry"), "{error}");
    assert!(!error.contains("next up"), "{error}");

    // A second `x` names the new placeholder.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-second");
    run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    assert!(error.contains("next up is CAPTURE at line 13"), "{error}");

    // Link forms use the no-running contract: link keeps the next-up tail
    // and the start hint, missing day files name the note, missing
    // sections reuse the whole-item phrasing, and multiple entries report
    // pre-image lines.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-missing-day");
    fs::remove_file(&day_file).expect("remove day");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:ready=x"],
    );
    assert!(
        error.contains("today's daily note `2026/20260928.md` does not exist"),
        "{error}"
    );
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-no-section");
    write_file(&day_file, "# 2026-09-28\n");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:ready=x"],
    );
    assert!(error.contains("has no Pomodoros section"), "{error}");
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-multiple");
    let contents = fs::read_to_string(&day_file).expect("read");
    write_file(
        &day_file,
        &contents.replace(
            "- [ ] () — SASE",
            "- [ ] (**1000-1030** [t:: 30m]) — SASE",
        ),
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:ready=x"],
    );
    assert!(error.contains("multiple open timed Pomodoros"), "{error}");
    assert!(error.contains("SASE at line 14"), "{error}");

    // Body-bearing hints name the item's own spelling.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-body-hint");
    write_file(&day_file, "## Pomodoros\n- [ ] () — CAPTURE\n");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["Draft docs @bob:draft-docs=x"],
    );
    assert!(error.contains("next up is CAPTURE at line 2"), "{error}");
    assert!(
        error.contains("use `Draft docs @bob:draft-docs=`"),
        "{error}"
    );

    // An unparseable range still closes without decrementing, with a
    // warning, leaving the range bytes untouched.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-bad-range");
    write_file(
        &day_file,
        "## Pomodoros\n\n- [ ] ( **0920-0950** [t:: 30m]) — BROKEN\n",
    );
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["kind"], "pomodoro_close");
    assert_eq!(json["pomodoro_close"]["decremented_minutes"], 0);
    assert_eq!(
        json["task_line"],
        "- [x] ( **0920-0950** [t:: 30m]) — BROKEN"
    );
    assert!(
        json["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|warning| warning
                .as_str()
                .is_some_and(|warning| warning
                    .contains("time range was left as written"))),
        "{}",
        json["warnings"]
    );

    // `p:1` stays literal entry text, so `x p:1` closes with the entry.
    // Strict `=` still fails without writing.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-prio");
    let before = fs::read_to_string(&day_file).expect("read");
    let output = bob_command()
        .arg("capture")
        .arg("--dry-run")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x p:1")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("inline %p1 dry run");
    assert_success(&output);
    assert_eq!(fs::read_to_string(&day_file).expect("read"), before);
    // A bare `=` is a start, not an incomplete close: with CAPTURE
    // running it restarts that session. Dry-run leaves the vault intact.
    let output = bob_command()
        .arg("capture")
        .arg("--dry-run")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("=")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("bare equals restart");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    assert_eq!(json["pomodoro_start"]["override"]["action"], "restart");
    assert_eq!(fs::read_to_string(&day_file).expect("read"), before);

    // A real `x` item with a child bullet lexes it as a Work Log entry:
    // an unnumbered bullet logs to the first worked task.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-child-line");
    let output = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00"),
        "x\n- detail\n",
    );
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("close json");
    assert_eq!(json["pomodoro_close"]["log"][0]["index"], 1);
    assert_eq!(json["pomodoro_close"]["log"][0]["text"], "detail");
    let after = fs::read_to_string(&day_file).expect("read");
    assert!(after.contains("- detail"), "{after}");
    // A mixed list still fails with the missing-number error and writes
    // nothing.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-child-mixed");
    let before_mixed = fs::read_to_string(&day_file).expect("read");
    let output = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00"),
        "x\n- 1 ok\n- detail\n",
    );
    assert!(!output.status.success());
    assert!(
        stdout(&output).contains("start each Work Log bullet"),
        "{}",
        format_output(&output)
    );
    assert_eq!(fs::read_to_string(&day_file).expect("read"), before_mixed);

    // Forced flags beyond `--route` fail on whole-item closes.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-forced");
    let clipboard = _temp.path().join("clipboard");
    write_executable(&clipboard, "#!/bin/sh\nprintf 'forced text'\n");
    for args in [
        vec!["--route", "bob"],
        vec!["--route", "bob", "--section", "Tasks"],
        vec!["--route", "bob", "--task", "ready"],
        vec!["--route", "bob", "--task-ref", "1:deadbeef"],
        vec!["--route", "bob", "--task", "ready", "--drawer", "FOO"],
    ] {
        let output = bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .args(&args)
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg("x")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00")
            .output()
            .expect("forced close");
        assert!(!output.status.success());
        assert!(
            stdout(&output).contains("cannot be combined with"),
            "{args:?}: {}",
            stdout(&output)
        );
    }
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--clip")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .output()
        .expect("clip close");
    assert!(!output.status.success());
    assert!(
        stdout(&output).contains("cannot be combined with --clip"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn capture_pomodoro_close_links_batches_and_files() {
    // Solo link: `^bob:ready=x` appends after `quick note`, closes as
    // `linked` with the non-close placement and `x` raw, and carries
    // second (capture-stop, ready, then web-capture).
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-linked");
    let json = run_close_json(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:ready=x"],
    );
    assert_eq!(json["kind"], "pomodoro_link");
    assert_eq!(json["placement"], "linked");
    assert_eq!(json["pomodoro_link_action"], "linked");
    assert_eq!(json["previous_status_symbol"], " ");
    assert_eq!(json["status_symbol"], "/");
    assert_eq!(json["pomodoro_close"]["raw"], "=x");
    assert_eq!(
        json["pomodoro_close"]["carried"],
        serde_json::json!([
            {"kind": "worked", "text": "[[bob#^capture-stop]]"},
            {"kind": "worked", "text": "[[bob#^ready]]"},
            {"kind": "deferred", "text": "[[bob#^web-capture]]"}
        ])
    );
    let day_after = fs::read_to_string(&day_file).expect("read day");
    assert_eq!(
        day_after,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "\t\t- Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- Wrote the plan\n",
            "\t- ~~[[sase#^axe-restart]]~~\n",
            "\t\t- Restarted axe\n",
            "\t- quick note\n",
            "\t- \u{1F345} [[bob#^ready]]\n",
            "- [ ] () — CAPTURE\n",
            "\t- [[bob#^capture-stop]]\n",
            "\t- [[bob#^ready]]\n",
            "\t- [[bob#^web-capture]]\n",
            "- [ ] () — SASE\n",
            "\t- [[sase#^recovery-panel]]\n",
        )
    );
    let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
    assert!(bob_after.contains(
        "- [/] #task Plain ready task [fresh:: 2026-09-28] [created::2026-09-20] ^ready\n"
    ));

    // Moved: the subtree leaves SASE for CAPTURE with the pre-image
    // source line, and the task ends In Progress.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-moved");
    let json = run_close_json(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^sase:recovery-panel=x"],
    );
    assert_eq!(json["kind"], "pomodoro_link");
    assert_eq!(json["placement"], "linked");
    assert_eq!(json["pomodoro_link_action"], "moved");
    assert_eq!(json["pomodoro_link_source"]["line"], 14);
    assert_eq!(json["pomodoro_link_source"]["name"], "SASE");
    assert_eq!(json["pomodoro_close"]["raw"], "=x");
    assert_eq!(json["status_symbol"], "/");
    let day_after = fs::read_to_string(&day_file).expect("read day");
    assert_eq!(
        day_after,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE\n",
            "\t- \u{1F345} [[bob#^capture-stop]]\n",
            "\t\t- Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- Wrote the plan\n",
            "\t- ~~[[sase#^axe-restart]]~~\n",
            "\t\t- Restarted axe\n",
            "\t- quick note\n",
            "\t- \u{1F345} [[sase#^recovery-panel]]\n",
            "- [ ] () — CAPTURE\n",
            "\t- [[bob#^capture-stop]]\n",
            "\t- [[sase#^recovery-panel]]\n",
            "\t- [[bob#^web-capture]]\n",
            "- [ ] () — SASE\n",
        )
    );
    let sase_after = fs::read_to_string(vault.join("sase.md")).expect("sase");
    assert!(sase_after.contains(
        "- [/] #task Recovery panel [fresh:: 2026-09-28] [created::2026-09-25] ^recovery-panel\n"
    ));

    // Already current: file post-images are byte-identical to plain `x`.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-current");
    let json = run_close_json(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:capture-stop=x"],
    );
    assert_eq!(json["pomodoro_link_action"], "already_current");
    assert_eq!(json["placement"], "linked");
    assert_eq!(json["pomodoro_close"]["raw"], "=x");
    let day_after = fs::read_to_string(&day_file).expect("read day");
    let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
    let sase_after = fs::read_to_string(vault.join("sase.md")).expect("sase");
    let (_temp, plain_vault, plain_day) =
        close_worked_vault("bob-cli-close-current-plain");
    run_close_json(&plain_vault, &plain_day, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(
        day_after,
        fs::read_to_string(&plain_day).expect("plain day")
    );
    assert_eq!(
        bob_after,
        fs::read_to_string(plain_vault.join("bob.md")).expect("plain bob")
    );
    assert_eq!(
        sase_after,
        fs::read_to_string(plain_vault.join("sase.md")).expect("plain sase")
    );

    // New task while closing keeps the new-task placement.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-new-task");
    let json = run_close_json(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["Draft docs @bob:draft-docs=x"],
    );
    assert_eq!(json["kind"], "pomodoro_task");
    assert_eq!(json["placement"], "inserted");
    assert_eq!(json["status_symbol"], "/");
    assert_eq!(json["pomodoro_close"]["raw"], "=x");
    assert_eq!(json["pomodoro_link_action"], "linked");
    let created = fs::read_to_string(vault.join("bob.md")).expect("bob");
    assert_eq!(
        created,
        concat!(
            "## Tasks\n",
            "\n",
            "- [/] #task Add support for `x` syntax! [fresh:: 2026-09-28] [created::2026-09-26] ^capture-stop\n",
            "\t- \u{1F6E0}\u{FE0F} **WORK LOG**\n",
            "\t\t- *2026-09-28 09:37* — Designed the `x` grammar\n",
            "\t\t\t- chose `x` for done\n",
            "\t\t- *2026-09-28 09:37* — Wrote the plan\n",
            "- [*] #task Add capture support for web URLs! [created::2026-09-21] ^web-capture\n",
            "- [ ] #task Plain ready task [created::2026-09-20] ^ready\n",
            "- [/] #task Draft docs [fresh:: 2026-09-28] [created_at:: 2026-09-28T09:37] [created::2026-09-28] ^draft-docs\n",
        )
    );

    // Solo-link closes across statuses: Ready, Blocked, Next, and In
    // Progress all end In Progress in both JSON and file.
    for (name, line, previous) in [
        ("ready", "- [ ] #task Ready ^ready\n", " "),
        ("blocked", "- [?] #task Blocked ^blocked\n", "?"),
        ("next", "- [*] #task Next ^next\n", "*"),
        ("progress", "- [/] #task Progress ^progress\n", "/"),
    ] {
        let (_temp, vault, day_file) =
            close_worked_vault(&format!("bob-cli-close-transition-{name}"));
        write_file(&vault.join("bob.md"), &format!("## Tasks\n\n{line}"));
        let json = run_close_json(
            &vault,
            &day_file,
            "2026-09-28 09:37:00",
            &[&format!("^bob:{name}=x")],
        );
        assert_eq!(json["kind"], "pomodoro_link", "{name}");
        assert_eq!(json["previous_status_symbol"], previous, "{name}");
        assert_eq!(json["status_symbol"], "/", "{name}");
        let task_line = json["task_line"].as_str().expect("task line");
        assert!(task_line.starts_with("- [/] #task"), "{name}: {task_line}");
        assert!(task_line.contains(&format!("^{name}")), "{task_line}");
        let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
        assert!(bob_after.contains(task_line), "{name}: {bob_after}");
    }

    // Done tasks fail; missing IDs hint at creation.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-gates");
    write_file(
        &vault.join("bob.md"),
        concat!("## Tasks\n", "\n", "- [x] #task Done ^done\n",),
    );
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:done=x"],
    );
    assert!(error.contains("only Ready, Blocked, Next"), "{error}");
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-missing");
    let error = run_close_expect_error(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:nope=x"],
    );
    assert!(error.contains("no task with block ID ^nope"), "{error}");

    // Batches compose; failures roll back.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-batch-adjust");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("-2\n\nx")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("batch");
    assert_success(&output);
    let before = fs::read_to_string(&day_file).expect("read");
    assert!(before.contains("(**0920-0940** [t:: 20m])"));

    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-batch-switch");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("x\n\n^sase:recovery-panel=")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("switch");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    assert_eq!(json["captures"][0]["kind"], "pomodoro_close");
    assert_eq!(json["captures"][1]["kind"], "pomodoro_link");

    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-batch-rollback");
    let before = fs::read_to_string(&day_file).expect("read");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("x\n\nx")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("rollback");
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(&day_file).expect("read"), before);

    // Dry-run prints identical JSON apart from `dry_run`, and writes
    // nothing.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-dry");
    let before_day = fs::read_to_string(&day_file).expect("read");
    let before_bob = fs::read_to_string(vault.join("bob.md")).expect("read");
    let before_sase = fs::read_to_string(vault.join("sase.md")).expect("read");
    let dry = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg("x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("dry");
    assert_success(&dry);
    let mut dry_json: serde_json::Value =
        serde_json::from_str(stdout(&dry).trim()).expect("json");
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(fs::read_to_string(&day_file).expect("read"), before_day);
    assert_eq!(
        fs::read_to_string(vault.join("bob.md")).expect("read"),
        before_bob
    );
    assert_eq!(
        fs::read_to_string(vault.join("sase.md")).expect("read"),
        before_sase
    );
    let mut real_json =
        run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    dry_json["dry_run"] = serde_json::json!(false);
    real_json["dry_run"] = serde_json::json!(false);
    assert_eq!(dry_json, real_json);

    // A relative `-b` applies every task effect instead of skipping them
    // with unreadable-target warnings, for both `x` and `^bob:ready=x`
    // (where the link step and the close both edit `bob.md`).
    for (name, args) in [
        ("bob-cli-close-relative-b", "x"),
        ("bob-cli-close-relative-link", "^bob:ready=x"),
    ] {
        let (_temp, vault, day_file) = close_worked_vault(name);
        let parent = vault.parent().expect("vault parent").to_path_buf();
        let vault_name = vault
            .file_name()
            .expect("vault name")
            .to_string_lossy()
            .into_owned();
        let output = bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault_name)
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(args)
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-09-28 09:37:00")
            .current_dir(&parent)
            .output()
            .expect("relative close");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("json");
        assert!(json["ok"].as_bool().unwrap_or(false), "{args}");
        assert!(
            json["warnings"].as_array().is_none_or(Vec::is_empty),
            "{args}: {:?}",
            json["warnings"]
        );
        let bob_after = fs::read_to_string(vault.join("bob.md")).expect("bob");
        assert!(bob_after.contains(
            "- [/] #task Add support for `x` syntax! [fresh:: 2026-09-28] [created::2026-09-26] ^capture-stop"
        ), "{args}");
        if args != "x" {
            assert!(bob_after.contains(
                "- [/] #task Plain ready task [fresh:: 2026-09-28] [created::2026-09-20] ^ready"
            ));
        }
    }

    // CRLF and missing final newline survive the close.
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-crlf");
    let contents = fs::read_to_string(&day_file).expect("read");
    fs::write(&day_file, contents.replace('\n', "\r\n")).expect("crlf");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["kind"], "pomodoro_close");
    let raw = fs::read(&day_file).expect("read");
    assert!(raw.windows(2).any(|pair| pair == b"\r\n"));

    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-no-newline");
    let contents = fs::read_to_string(&day_file).expect("read");
    let trimmed = contents.trim_end_matches('\n').to_string();
    fs::write(&day_file, &trimmed).expect("trim");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["kind"], "pomodoro_close");
    let raw = fs::read(&day_file).expect("read");
    assert!(!raw.ends_with(b"\n"));

    // CRLF and a missing final newline survive in a task note too, with
    // task effects still applied.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-note-crlf");
    let note = vault.join("bob.md");
    let contents = fs::read_to_string(&note).expect("read");
    fs::write(&note, contents.replace('\n', "\r\n")).expect("crlf");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["kind"], "pomodoro_close");
    let raw = fs::read(&note).expect("read");
    assert!(raw.windows(2).any(|pair| pair == b"\r\n"));
    assert!(String::from_utf8_lossy(&raw).contains(
        "- [/] #task Add support for `x` syntax! [fresh:: 2026-09-28] [created::2026-09-26] ^capture-stop"
    ));

    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-note-no-newline");
    let note = vault.join("bob.md");
    let contents = fs::read_to_string(&note).expect("read");
    let trimmed = contents.trim_end_matches('\n').to_string();
    fs::write(&note, &trimmed).expect("trim");
    let json = run_close_json(&vault, &day_file, "2026-09-28 09:37:00", &["x"]);
    assert_eq!(json["kind"], "pomodoro_close");
    let raw = fs::read(&note).expect("read");
    assert!(!raw.ends_with(b"\n"));
    assert!(String::from_utf8_lossy(&raw).contains(
        "- [/] #task Add support for `x` syntax! [fresh:: 2026-09-28] [created::2026-09-26] ^capture-stop"
    ));
}

#[test]
fn capture_pomodoro_close_reports_full_blocks() {
    let (_temp, vault, day_file) = close_worked_vault("bob-cli-close-blocks");
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(
        json["pomodoro_blocks"],
        serde_json::json!([
            {
                "relative_target": "2026/20260928.md",
                "line": 5,
                "name": "CAPTURE",
                "time_range": "0920-0940",
                "status": "completed",
                "created": false,
                "roles": ["closed"],
                "lines": [
                    {
                        "text": "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
                        "depth": 0,
                        "change": "changed",
                        "before": "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
                    },
                    {
                        "text": "\t- 🍅 [[bob#^capture-stop]]",
                        "depth": 1,
                        "change": "changed",
                        "before": "\t- [[bob#^capture-stop]]",
                    },
                    {
                        "text": "\t\t- Designed the `x` grammar",
                        "depth": 2,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t\t\t- chose `x` for done",
                        "depth": 3,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t\t- Wrote the plan",
                        "depth": 2,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t- [[bob#^web-capture]]#",
                        "depth": 1,
                        "change": "removed",
                    },
                    {
                        "text": "\t- ~~[[sase#^axe-restart]]~~",
                        "depth": 1,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t\t- Restarted axe",
                        "depth": 2,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t- quick note",
                        "depth": 1,
                        "change": "unchanged",
                    },
                ],
            },
            {
                "relative_target": "2026/20260928.md",
                "line": 13,
                "name": "CAPTURE",
                "status": "queued",
                "created": true,
                "roles": ["next"],
                "lines": [
                    {
                        "text": "- [ ] () — CAPTURE",
                        "depth": 0,
                        "change": "added",
                    },
                    {
                        "text": "\t- [[bob#^capture-stop]]",
                        "depth": 1,
                        "change": "added",
                        "marks": [
                            {
                                "kind": "in_progress",
                                "place": "before",
                                "order": 30,
                                "glyph": "in_progress",
                                "symbol": "circle.lefthalf.filled",
                                "tone": "warn",
                                "label": "In progress",
                            }
                        ],
                        "link_range": [3, 24],
                    },
                    {
                        "text": "\t- [[bob#^web-capture]]",
                        "depth": 1,
                        "change": "added",
                    },
                ],
            },
        ])
    );
}

#[test]
fn capture_pomodoro_close_reports_unchanged_next_block() {
    let temp = TempDir::new("bob-cli-close-unchanged-next");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    let day_before = concat!(
        "## Pomodoros\n",
        "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE\n",
        "\t- quick note\n",
        "- [ ] () — PLAN\n",
        "\t- [[#^gtd]]\n",
    );
    write_file(&day_file, day_before);

    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(day_before, &day_after, &json);
    assert_eq!(
        json["pomodoro_blocks"],
        serde_json::json!([
            {
                "relative_target": "2026/20260928.md",
                "line": 2,
                "name": "CAPTURE",
                "time_range": "0920-0940",
                "status": "completed",
                "created": false,
                "roles": ["closed"],
                "lines": [
                    {
                        "text": "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
                        "depth": 0,
                        "change": "changed",
                        "before": "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
                    },
                    {
                        "text": "\t- quick note",
                        "depth": 1,
                        "change": "unchanged",
                    },
                ],
            },
            {
                "relative_target": "2026/20260928.md",
                "line": 4,
                "name": "PLAN",
                "status": "queued",
                "created": false,
                "roles": ["next"],
                "lines": [
                    {
                        "text": "- [ ] () — PLAN",
                        "depth": 0,
                        "change": "unchanged",
                    },
                    {
                        "text": "\t- [[#^gtd]]",
                        "depth": 1,
                        "change": "unchanged",
                    },
                ],
            },
        ])
    );
}

#[test]
fn capture_pomodoro_close_tracks_blocks_past_day_file_work_log() {
    // A linked task living in the day file above `## Pomodoros` makes the
    // close insert Work Log lines there, so the ledger-reported lines go
    // stale against the final staged text.
    let temp = TempDir::new("bob-cli-close-day-work-log");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_file(
        &day_file,
        concat!(
            "# Day\n",
            "\n",
            "- [*] #task Build thing [created::2026-09-28] ^build\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE\n",
            "\t- [[#^build]]\n",
            "\t\t- did stuff\n",
            "- [ ] () — PLAN\n",
            "\t- [[#^gtd]]\n",
        ),
    );

    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    let blocks = &json["pomodoro_blocks"];
    assert_eq!(blocks[0]["name"], "CAPTURE");
    assert_eq!(blocks[0]["line"], 8);
    assert_eq!(blocks[0]["roles"], serde_json::json!(["closed"]));
    assert_eq!(
        blocks[0]["lines"][0],
        serde_json::json!({
            "text": "- [x] (**0920-0940** [t:: 20m]) — CAPTURE",
            "depth": 0,
            "change": "changed",
            "before": "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE",
        })
    );
    assert_eq!(blocks[1]["name"], "CAPTURE");
    assert_eq!(blocks[1]["line"], 11);
    assert_eq!(blocks[1]["roles"], serde_json::json!(["next"]));
    assert_eq!(blocks[1]["created"], true);
}

#[test]
fn capture_pomodoro_close_maps_repeated_name_after_multiple_work_log_lines() {
    let temp = TempDir::new("bob-cli-close-repeated-name-work-log");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_file(
        &day_file,
        concat!(
            "# Day\n",
            "\n",
            "- [*] #task Build thing [created::2026-09-28] ^build\n",
            "\n",
            "## Pomodoros\n",
            "- [x] (**0920-0940** [t:: 20m]) — CAPTURE\n",
            "- [ ] (**0920-0950** [t:: 30m]) — CAPTURE\n",
            "\t- [[#^build]]\n",
            "\t\t- did stuff\n",
        ),
    );

    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x\n- 1 wrote the first part\n  - added a detail\n- 1 wrote the second part"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);

    let expected = "- [x] (**0920-0940** [t:: 20m]) — CAPTURE";
    assert_eq!(json["pomodoro_close"]["entry_line"], expected);
    assert_eq!(json["task_line"], expected);
    let matching_lines = day_after
        .lines()
        .enumerate()
        .filter_map(|(index, line)| (line == expected).then_some(index + 1))
        .collect::<Vec<_>>();
    assert_eq!(matching_lines.len(), 2, "{day_after}");
    assert_eq!(json["pomodoro_blocks"][0]["line"], matching_lines[1]);
    assert_eq!(
        json["pomodoro_blocks"][0]["roles"],
        serde_json::json!(["closed"])
    );
    assert_eq!(json["pomodoro_blocks"][0]["lines"][0]["text"], expected);
    assert_eq!(
        json["pomodoro_close"]["log"],
        serde_json::json!([
            {
                "index": 1,
                "text": "wrote the first part",
                "details": ["added a detail"]
            },
            {"index": 1, "text": "wrote the second part"}
        ])
    );
}

#[test]
fn capture_pomodoro_close_maps_unnamed_session_after_day_file_work_log() {
    let temp = TempDir::new("bob-cli-close-unnamed-work-log");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_file(
        &day_file,
        concat!(
            "# Day\n",
            "\n",
            "- [*] #task Build thing [created::2026-09-28] ^build\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**0920-0950** [t:: 30m])\n",
            "\t- [[#^build]]\n",
            "\t\t- did stuff\n",
        ),
    );

    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);

    let expected = "- [x] (**0920-0940** [t:: 20m])";
    assert_eq!(
        json["pomodoro_close"]["pomodoro_name"],
        serde_json::Value::Null
    );
    assert_eq!(json["pomodoro_close"]["entry_line"], expected);
    assert_eq!(json["task_line"], expected);
    assert_eq!(json["pomodoro_blocks"][0]["lines"][0]["text"], expected);
}

#[test]
fn capture_pomodoro_close_link_reports_moved_source_and_next() {
    // Close link form with a queued link: the closed entry carries the
    // `closed` ref from its pre-link running line, the moved source the
    // `unlinked` ref, and the next entry the `next` ref.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-blocks");
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^sase:recovery-panel=x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(json["kind"], "pomodoro_link");
    assert_eq!(json["pomodoro_link_action"], "moved");
    let blocks = &json["pomodoro_blocks"];
    assert_eq!(blocks.as_array().map(Vec::len), Some(3));
    assert_eq!(blocks[0]["name"], "CAPTURE");
    assert_eq!(blocks[0]["line"], 5);
    assert_eq!(blocks[0]["roles"], serde_json::json!(["closed"]));
    assert_eq!(blocks[0]["created"], false);
    assert_eq!(
        blocks[0]["lines"].as_array().map(Vec::len),
        Some(10),
        "{blocks}"
    );
    assert_eq!(
        blocks[0]["lines"][9],
        serde_json::json!({
            "text": "\t- 🍅 [[sase#^recovery-panel]]",
            "depth": 1,
            "change": "added",
        })
    );
    assert_eq!(blocks[1]["name"], "SASE");
    assert_eq!(blocks[1]["line"], 18);
    assert_eq!(blocks[1]["roles"], serde_json::json!(["unlinked"]));
    assert_eq!(
        blocks[1]["lines"][1],
        serde_json::json!({
            "text": "\t- [[sase#^recovery-panel]]",
            "depth": 1,
            "change": "removed",
        })
    );
    assert_eq!(blocks[2]["name"], "CAPTURE");
    assert_eq!(blocks[2]["line"], 14);
    assert_eq!(blocks[2]["roles"], serde_json::json!(["next"]));
    assert_eq!(blocks[2]["created"], true);
}

#[test]
fn capture_pomodoro_close_link_reports_already_current() {
    // Close link form when the link already runs: no source moves, so the
    // closed and next blocks are the whole story.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-current-blocks");
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["^bob:capture-stop=x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(json["kind"], "pomodoro_link");
    assert_eq!(json["pomodoro_link_action"], "already_current");
    let blocks = &json["pomodoro_blocks"];
    assert_eq!(blocks.as_array().map(Vec::len), Some(2));
    assert_eq!(blocks[0]["name"], "CAPTURE");
    assert_eq!(blocks[0]["line"], 5);
    assert_eq!(blocks[0]["roles"], serde_json::json!(["closed"]));
    assert_eq!(blocks[1]["name"], "CAPTURE");
    assert_eq!(blocks[1]["line"], 13);
    assert_eq!(blocks[1]["roles"], serde_json::json!(["next"]));
    assert_eq!(blocks[1]["created"], true);
    assert_eq!(
        blocks[1]["lines"],
        serde_json::json!([
            {
                "text": "- [ ] () — CAPTURE",
                "depth": 0,
                "change": "added",
            },
            {
                "text": "\t- [[bob#^capture-stop]]",
                "depth": 1,
                "change": "added",
                "marks": [
                    {
                        "kind": "in_progress",
                        "place": "before",
                        "order": 30,
                        "glyph": "in_progress",
                        "symbol": "circle.lefthalf.filled",
                        "tone": "warn",
                        "label": "In progress",
                    }
                ],
                "link_range": [3, 24],
            },
            {
                "text": "\t- [[bob#^web-capture]]",
                "depth": 1,
                "change": "added",
            },
        ])
    );
}

#[test]
fn capture_pomodoro_close_link_drops_own_dependency_and_closes() {
    // PDG19 (§13.15): close-link on a target whose only reason is its
    // own open prerequisites drops those links and then links and
    // closes exactly like an unblocked target.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-drop");
    let target_before = concat!(
        "- [?] #task Blocked work ^blocked\n",
        "\t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n",
    );
    write_file(&vault.join("cash.md"), target_before);
    write_file(&vault.join("job.md"), "- [ ] #task Prep work ^prep\n");
    let dry_human = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--")
        .arg("@cash:blocked=x")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-09-28 09:37:00")
        .output()
        .expect("dry-run close-link drop");
    assert_success(&dry_human);
    let human = stdout(&dry_human);
    assert!(human.contains("would close"), "{human}");
    assert!(
        human.contains("⛓️ would drop dependency on [[job#^prep]]"),
        "{human}"
    );
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["@cash:blocked=x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(
        json["previous_task_line"],
        target_before.lines().next().unwrap(),
        "{json}"
    );
    assert_eq!(json["previous_status_symbol"], "?", "{json}");
    assert_eq!(json["status_changed"], true, "{json}");
    assert!(json.get("pomodoro_close").is_some(), "{json}");
    assert!(json.get("link_guard").is_none(), "{json}");
    assert_eq!(
        json["dropped_dependencies"],
        serde_json::json!([{
            "note_path": "job.md",
            "block_id": "prep",
            "link": "[[job#^prep]]",
            "text": "Prep work",
            "status_symbol": " ",
            "status_name": "Ready",
        }]),
        "{json}"
    );
    assert!(
        json["task_blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["roles"]
                == serde_json::json!(["dependency_dropped"])),
        "drop block is reported: {json}"
    );
    let target_after =
        fs::read_to_string(vault.join("cash.md")).expect("read target");
    assert!(!target_after.contains("DEPENDS ON"), "{target_after}");
    assert!(!target_after.contains("dependsOn::"), "{target_after}");
    assert!(
        day_after.contains("[[cash#^blocked]]"),
        "link lands under the closing entry:\n{day_after}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("job.md")).expect("read prereq"),
        "- [ ] #task Prep work ^prep\n"
    );
}

#[test]
fn capture_pomodoro_close_link_on_project_task_refuses_drop() {
    // PDG24 (§13.15): close-link on a `^prj` with an open prerequisite
    // refuses the drop. The task keeps `[?]` (never rises on a history
    // link), the link still lands under the closing entry as history,
    // the open prerequisite rises, and the result reports `not_linked`
    // with `drop_refused: project_task`.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-link-drop-refused");
    let target_before = concat!(
        "---\ntype: \"[[project]]\"\nstatus: wip\n---\n",
        "- [?] #task Ship it #prj #hide ^prj\n",
        "\t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n",
    );
    write_file(&vault.join("cash.md"), target_before);
    write_file(&vault.join("job.md"), "- [ ] #task Prep work ^prep\n");
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let day_before = day_before.replace(
        "\t- [[bob#^capture-stop]]\n",
        "\t- [[bob#^capture-stop]]\n\t- [[cash#^prj|stale]]\n",
    );
    write_file(&day_file, &day_before);
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["@cash:prj=x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(json["status_symbol"], "?", "{json}");
    assert_eq!(json["status_changed"], false, "{json}");
    assert!(json.get("pomodoro_close").is_some(), "{json}");
    assert_eq!(
        json["consumed_links"].as_array().unwrap().len(),
        1,
        "{json}"
    );
    assert_eq!(
        json["consumed_links"][0]["link"], "[[cash#^prj|stale]]",
        "{json}"
    );
    assert_eq!(json["consumed_links"][0]["action"], "notes_kept", "{json}");
    assert_eq!(
        json["consumed_links"][0]["pomodoro"]["removed"], false,
        "{json}"
    );
    assert_eq!(
        json["link_guard"]["reasons"],
        serde_json::json!(["local_dependency"]),
        "{json}"
    );
    assert_eq!(json["link_guard"]["drop_refused"], "project_task", "{json}");
    assert!(
        json["link_guard"]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("dependencies kept: edit a project's prerequisites"),
        "{json}"
    );
    assert!(json.get("dropped_dependencies").is_none(), "{json}");
    assert_eq!(
        fs::read_to_string(vault.join("cash.md")).expect("read target"),
        target_before
    );
    assert!(
        day_after.contains("[[cash#^prj]]"),
        "history link lands under the closing entry:\n{day_after}"
    );
    assert!(!day_after.contains("[[cash#^prj|stale]]"), "{day_after}");
    assert!(day_after.contains("Ship it"), "{day_after}");
    assert!(
        !day_after.contains("Ship it #prj"),
        "kept-notes strip tags: {day_after}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("job.md")).expect("read prereq"),
        "- [*] #task Prep work ^prep\n"
    );
}

#[test]
fn capture_pomodoro_close_task_reports_closed_and_next() {
    // Body-bearing close (`<text> @route:block-id=x`): the new task links
    // into the running entry before it closes, so the closed and next
    // refs cover both blocks with no moved source.
    let (_temp, vault, day_file) =
        close_worked_vault("bob-cli-close-task-blocks");
    let day_before = fs::read_to_string(&day_file).expect("read day before");
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-09-28 09:37:00",
        &["Draft docs @bob:draft-docs=x"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(&day_before, &day_after, &json);
    assert_eq!(json["kind"], "pomodoro_task");
    assert_eq!(json["pomodoro_link_action"], "linked");
    let blocks = &json["pomodoro_blocks"];
    assert_eq!(blocks.as_array().map(Vec::len), Some(2));
    assert_eq!(blocks[0]["name"], "CAPTURE");
    assert_eq!(blocks[0]["roles"], serde_json::json!(["closed"]));
    assert_eq!(blocks[1]["name"], "CAPTURE");
    assert_eq!(blocks[1]["roles"], serde_json::json!(["next"]));
    assert_eq!(blocks[1]["created"], true);
}

#[test]
fn close_sorts_the_ledger_and_forwards_close_coordinates() {
    let temp = TempDir::new("bob-cli-close-sorts-ledger");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026/20261204.md");
    write_toggle_task_settings(&vault);
    write_file(
        &day_file,
        concat!(
            "## Pomodoros\n",
            "- [x] (**0700-0710** [t:: 10m]) — FIX\n",
            "- [ ] (**0755-0820** [t:: 25m]) — READ\n",
            "  - 🍅 [[tasks#^read]]\n",
            "- [ ] () — WRITE\n",
            "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
            "  - 🍅 ~~[[#^meet]]~~\n",
        ),
    );
    write_file(&vault.join("tasks.md"), "- [ ] #task Read ^read\n");

    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-12-04 08:51:00",
        &["x"],
    );
    let day = fs::read_to_string(&day_file).expect("read sorted daily note");
    let close = &json["pomodoro_close"];
    let read_line = headline_line(&day, "— READ");
    let meet_line = headline_line(&day, "— MEET");
    assert!(read_line < meet_line, "closed row order:\n{day}");
    assert_eq!(close["pomodoro_line"], read_line, "{json}");
    assert_eq!(
        close["entry_line"],
        day.lines().nth(read_line - 1).unwrap(),
        "{json}\n{day}"
    );
    for key in ["task_links", "tasks"] {
        for row in close[key].as_array().into_iter().flatten() {
            let line = row["ledger_line"].as_u64().unwrap() as usize;
            assert!(
                day.lines().nth(line - 1).unwrap().contains("tasks#^read"),
                "{key} coordinate {line} does not point to the READ link:\n{day}"
            );
        }
    }
    if let Some(line) = close["next_pomodoro"]["line"].as_u64() {
        assert!(
            day.lines()
                .nth(line as usize - 1)
                .unwrap()
                .starts_with("- "),
            "next line must point to a ledger entry:\n{day}"
        );
    }
    let read_block = block_named(&json, "READ");
    assert_eq!(read_block["line"], read_line, "{json}");
}

/// bob-cli-qa fixture: empty open BUILD, then a closed timed WORK with a
/// child Task Link. `x=build` at 11:00 records BUILD and files it after
/// WORK without dropping WORK's time or child.
fn timed_entry_record_vault(
    name: &str,
    day_body: &str,
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20261008.md");
    write_toggle_task_settings(&vault);
    write_file(&day_file, day_body);
    write_file(&vault.join("jobs.md"), "- [*] #task Early work ^early\n");
    (temp, vault, day_file)
}

fn block_named<'a>(
    json: &'a serde_json::Value,
    name: &str,
) -> &'a serde_json::Value {
    json["pomodoro_blocks"]
        .as_array()
        .expect("pomodoro_blocks array")
        .iter()
        .find(|block| block["name"] == name)
        .unwrap_or_else(|| panic!("missing {name} block: {json}"))
}

fn headline_line(day: &str, needle: &str) -> usize {
    day.lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
        .unwrap_or_else(|| panic!("missing headline {needle:?} in:\n{day}"))
}

#[test]
fn capture_pomodoro_record_preserves_closed_timed_entry_with_child() {
    // Exact bob-cli-qa repro: debug builds used to panic
    // `pomodoro block ref names a non-entry headline` because the Next
    // ref kept WORK's pre-move line, which landed on the child after
    // chronological filing.
    let day_before = concat!(
        "# 2026-10-08\n",
        "\n",
        "## Pomodoros\n",
        "\n",
        "- [ ] () — BUILD\n",
        "- [x] (**0700-0800** [t:: 60m]) — WORK\n",
        "  - [[jobs#^early]]\n",
    );
    let (_temp, vault, day_file) =
        timed_entry_record_vault("bob-cli-qa-timed-child", day_before);
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-10-08 11:00:00",
        &["x=build"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_eq!(json["ok"], true, "{json}");
    assert_eq!(json["kind"], "pomodoro_past", "{json}");
    assert_pomodoro_blocks_cover_changes(day_before, &day_after, &json);
    assert!(
        json["pomodoro_blocks"]
            .as_array()
            .is_some_and(|b| !b.is_empty()),
        "release must not omit pomodoro_blocks: {json}"
    );
    let work = "- [x] (**0700-0800** [t:: 60m]) — WORK";
    let child = "  - [[jobs#^early]]";
    assert!(day_after.contains(work), "closed time kept:\n{day_after}");
    assert!(day_after.contains(child), "child link kept:\n{day_after}");
    let work_at = day_after.find(work).expect("work");
    let child_at = day_after.find(child).expect("child");
    let build_at = day_after.find("— BUILD").expect("recorded BUILD");
    assert!(
        work_at < child_at && child_at < build_at,
        "WORK block stays together and files before recorded BUILD:\n{day_after}"
    );
    let recorded = block_named(&json, "BUILD");
    assert_eq!(recorded["time_range"], "1035-1100", "{recorded}");
    assert_eq!(recorded["status"], "completed", "{recorded}");
    assert_eq!(recorded["roles"], serde_json::json!(["recorded"]));
    assert_eq!(
        recorded["line"],
        headline_line(&day_after, "— BUILD"),
        "{recorded}\n{day_after}"
    );
    assert_eq!(
        recorded["relative_target"], "2026/20261008.md",
        "{recorded}"
    );
    let next = block_named(&json, "WORK");
    assert_eq!(next["time_range"], "0700-0800", "{next}");
    assert_eq!(next["status"], "completed", "{next}");
    assert_eq!(next["created"], false, "{next}");
    assert_eq!(
        next["line"],
        headline_line(&day_after, "— WORK"),
        "{next}\n{day_after}"
    );
    let lines = next["lines"].as_array().expect("WORK lines");
    assert_eq!(lines[0]["text"], work, "{next}");
    assert_eq!(lines[0]["change"], "unchanged", "{next}");
    assert_eq!(lines[1]["text"], child, "{next}");
    assert_eq!(lines[1]["change"], "unchanged", "{next}");
}

#[test]
fn capture_pomodoro_record_preserves_childless_timed_entry() {
    // decisions:consumption-keeps-notes-and-recorded-time: a closed
    // timed row stays even when it has no children.
    let day_before = concat!(
        "# 2026-10-08\n",
        "\n",
        "## Pomodoros\n",
        "\n",
        "- [ ] () — BUILD\n",
        "- [x] (**0700-0800** [t:: 60m]) — WORK\n",
    );
    let (_temp, vault, day_file) =
        timed_entry_record_vault("bob-cli-qa-childless-timed", day_before);
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-10-08 11:00:00",
        &["x=build"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(day_before, &day_after, &json);
    let work = "- [x] (**0700-0800** [t:: 60m]) — WORK";
    assert!(
        day_after.contains(work),
        "childless timed kept:\n{day_after}"
    );
    let work_at = day_after.find(work).expect("work");
    let build_at = day_after.find("— BUILD").expect("build");
    assert!(
        work_at < build_at,
        "WORK files before recorded BUILD:\n{day_after}"
    );
    let recorded = block_named(&json, "BUILD");
    assert_eq!(recorded["time_range"], "1035-1100", "{recorded}");
    assert_eq!(recorded["roles"], serde_json::json!(["recorded"]));
    let next = block_named(&json, "WORK");
    assert_eq!(next["time_range"], "0700-0800", "{next}");
    assert_eq!(
        next["line"],
        headline_line(&day_after, "— WORK"),
        "{next}\n{day_after}"
    );
    assert_eq!(next["lines"][0]["text"], work, "{next}");
    assert_eq!(next["lines"][0]["change"], "unchanged", "{next}");
}

#[test]
fn capture_pomodoro_record_preserves_reordered_closed_entry() {
    // BUILD sits between two closed timed entries. Filing inserts the
    // recorded row after WORK and before LATER, keeps both children, and
    // does not steal the trailing same-name BUILD placeholder.
    let day_before = concat!(
        "# 2026-10-08\n",
        "\n",
        "## Pomodoros\n",
        "\n",
        "- [x] (**0700-0800** [t:: 60m]) — WORK\n",
        "  - [[jobs#^early]]\n",
        "- [ ] () — BUILD\n",
        "- [x] (**1200-1230** [t:: 30m]) — LATER\n",
        "  - [[jobs#^late]]\n",
        "- [ ] () — BUILD\n",
    );
    let (_temp, vault, day_file) =
        timed_entry_record_vault("bob-cli-qa-reorder-closed", day_before);
    write_file(
        &vault.join("jobs.md"),
        concat!(
            "- [*] #task Early work ^early\n",
            "- [*] #task Late work ^late\n",
        ),
    );
    let json = capture_json_dry_run_matches_real(
        &vault,
        &day_file,
        "2026-10-08 11:00:00",
        &["x=build"],
    );
    let day_after = fs::read_to_string(&day_file).expect("read day after");
    assert_pomodoro_blocks_cover_changes(day_before, &day_after, &json);
    let work = "- [x] (**0700-0800** [t:: 60m]) — WORK";
    let work_child = "  - [[jobs#^early]]";
    let later = "- [x] (**1200-1230** [t:: 30m]) — LATER";
    let later_child = "  - [[jobs#^late]]";
    let queued = "- [ ] () — BUILD";
    for needle in [work, work_child, later, later_child, queued] {
        assert!(
            day_after.contains(needle),
            "missing {needle:?}:\n{day_after}"
        );
    }
    let work_line = headline_line(&day_after, "— WORK");
    let later_line = headline_line(&day_after, "— LATER");
    let recorded_line = day_after
        .lines()
        .position(|line| line.contains("— BUILD") && line.contains("[x]"))
        .map(|index| index + 1)
        .expect("recorded BUILD");
    let queued_line = headline_line(&day_after, "- [ ] () — BUILD");
    assert!(
        work_line < recorded_line
            && recorded_line < later_line
            && later_line < queued_line,
        "recorded BUILD files between WORK and LATER:\n{day_after}"
    );
    let recorded = block_named(&json, "BUILD");
    assert_eq!(recorded["time_range"], "1035-1100", "{recorded}");
    assert_eq!(recorded["status"], "completed", "{recorded}");
    assert_eq!(recorded["roles"], serde_json::json!(["recorded"]));
    assert_eq!(recorded["line"], recorded_line, "{recorded}\n{day_after}");
    let next = block_named(&json, "LATER");
    assert_eq!(next["time_range"], "1200-1230", "{next}");
    assert_eq!(next["line"], later_line, "{next}\n{day_after}");
    assert_eq!(next["lines"][0]["text"], later, "{next}");
    assert_eq!(next["lines"][0]["change"], "unchanged", "{next}");
    assert_eq!(next["lines"][1]["text"], later_child, "{next}");
    assert_eq!(next["lines"][1]["change"], "unchanged", "{next}");
    let queued_blocks = json["pomodoro_blocks"]
        .as_array()
        .expect("blocks")
        .iter()
        .filter(|block| block["name"] == "BUILD" && block["status"] == "queued")
        .count();
    assert_eq!(
        queued_blocks, 0,
        "trailing same-name BUILD is not the next identity: {json}"
    );
}
