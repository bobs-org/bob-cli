//! Additive `bob capture -T/--took` on one whole-item `!note:id` close.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-16 14:53:00";
const TEACHING: &str = "--took expects 0 or a duration from the x= grammar (for example 1, 3!, 2~1245, or fix2)";

const GOLDEN_DAY_BEFORE: &str = concat!(
    "## Pomodoros\n",
    "\n",
    "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
    "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
    "- [ ] () — READ\n",
    "  - [[dev#^ref-claude-reset-support-request]]\n",
);

const GOLDEN_DAY_AFTER: &str = concat!(
    "## Pomodoros\n",
    "\n",
    "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
    "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
    "- [x] (**1450-1455** [t:: 5m]) — READ\n",
    "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~\n",
);

const GOLDEN_TASK: &str =
    "- [ ] Read Claude reset support request #task ^ref-claude-reset-support-request\n";

fn write_day(vault: &Path, body: &str) -> PathBuf {
    let day = vault.join("2026").join("20261216.md");
    write_file(&day, body);
    day
}

fn took_vault(
    name: &str,
    task: &str,
    day_body: &str,
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(&vault.join("sase.md"), task);
    let day = write_day(&vault, day_body);
    (temp, vault, day)
}

fn open_vault(name: &str) -> (TempDir, PathBuf, PathBuf) {
    took_vault(
        name,
        "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^fix-flaky]]\n",
        ),
    )
}

fn golden_vault(name: &str) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(&vault.join("dev.md"), GOLDEN_TASK);
    let day = write_day(&vault, GOLDEN_DAY_BEFORE);
    (temp, vault, day)
}

fn run_capture(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> std::process::Output {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .env("NO_COLOR", "1")
        .arg("capture")
        .arg("-b")
        .arg(vault);
    for flag in extra {
        command.arg(flag);
    }
    command.arg("--");
    for arg in text {
        command.arg(arg);
    }
    command.output().expect("run bob capture")
}

fn run_json(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> serde_json::Value {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(vault, day, &flags, text);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn run_raw(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> (std::process::ExitStatus, serde_json::Value) {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(vault, day, &flags, text);
    let value = serde_json::from_str(stdout(&output).trim())
        .expect("capture JSON envelope");
    (output.status, value)
}

fn day_text(day: &Path) -> String {
    fs::read_to_string(day).expect("read day")
}

fn pomodoro_body(text: &str) -> String {
    text.split("\n## Gaps\n").next().unwrap_or(text).to_string()
}

fn note_text(vault: &Path, name: &str) -> String {
    fs::read_to_string(vault.join(name)).expect("read note")
}

#[test]
fn open_task_records_past_row_and_receipt() {
    let (_t, vault, day) = open_vault("bob-cli-took-open");
    let before_day = day_text(&day);
    let before_note = note_text(&vault, "sase.md");
    let dry = run_json(
        &vault,
        &day,
        &["--dry-run", "-T", "1"],
        &["!sase:fix-flaky"],
    );
    assert_eq!(day_text(&day), before_day);
    assert_eq!(note_text(&vault, "sase.md"), before_note);
    let value = run_json(&vault, &day, &["-T", "1"], &["!sase:fix-flaky"]);
    let mut dry_cmp = dry.clone();
    dry_cmp["dry_run"] = serde_json::json!(false);
    assert_eq!(dry_cmp["took"], value["took"], "{dry} vs {value}");
    assert_eq!(dry["dry_run"], true);
    assert_eq!(value["dry_run"], false);
    assert_eq!(value["ok"], true);
    assert_eq!(value["kind"], "task_complete");
    assert_eq!(value["task_complete"]["action"], "completed");
    let took = &value["took"];
    assert_eq!(took["answer"], "1");
    assert_eq!(took["outcome"], "recorded");
    assert_eq!(took["disposition"], "moved");
    assert_eq!(took["row"]["name"], "READ");
    assert_eq!(took["row"]["window"], "1450-1455");
    assert_eq!(took["row"]["minutes"], 5);
    assert_eq!(took["row"]["clock"], "on");
    assert_eq!(took["source"]["name"], "READ");
    assert_eq!(took["source"]["removed"], true);
    assert_eq!(
        day_text(&day),
        concat!(
            "## Pomodoros\n",
            "- [x] (**1450-1455** [t:: 5m]) — READ\n",
            "  - 🍅 ~~[[sase#^fix-flaky]]~~\n",
        )
    );
    assert!(
        note_text(&vault, "sase.md").contains("[completion:: 2026-12-16]"),
        "{}",
        note_text(&vault, "sase.md")
    );
}

#[test]
fn open_task_human_receipt_then_existing_tail() {
    let (_t, vault, day) = open_vault("bob-cli-took-human");
    let output = run_capture(&vault, &day, &["-T", "1"], &["!sase:fix-flaky"]);
    assert_success(&output);
    let human = stdout(&output);
    let receipt = human
        .lines()
        .find(|line| line.contains("Done ·"))
        .unwrap_or("");
    assert!(receipt.contains("Done · READ 14:50–14:55 · 5m"), "{human}");
    assert!(human.contains("completed"), "{human}");
}

#[test]
fn already_done_today_is_ledger_only() {
    let (_t, vault, day) = took_vault(
        "bob-cli-took-already-done",
        "- [x] #task Fix flaky gkeep test [completion:: 2026-12-16] ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^fix-flaky]]\n",
        ),
    );
    let before_note = note_text(&vault, "sase.md");
    let value = run_json(&vault, &day, &["-T", "1"], &["!sase:fix-flaky"]);
    assert_eq!(value["task_complete"]["action"], "already_done");
    assert_eq!(value["status_changed"], false);
    assert_eq!(value["took"]["outcome"], "recorded");
    assert_eq!(value["took"]["disposition"], "moved");
    assert_eq!(note_text(&vault, "sase.md"), before_note);
    assert_eq!(
        day_text(&day),
        concat!(
            "## Pomodoros\n",
            "- [x] (**1450-1455** [t:: 5m]) — READ\n",
            "  - 🍅 ~~[[sase#^fix-flaky]]~~\n",
        )
    );
}

#[test]
fn moved_child_notes_belong_to_the_new_recorded_block() {
    let (_t, vault, day) = took_vault(
        "bob-cli-took-child",
        "- [ ] #task Read report ^read\n- [ ] #task Other ^other\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^read]]\n",
            "    - Keep this note\n",
            "  - [[sase#^other]]\n",
        ),
    );
    let value = run_json(&vault, &day, &["-T", "1"], &["!sase:read"]);
    let recorded = value["pomodoro_blocks"]
        .as_array()
        .expect("blocks")
        .iter()
        .find(|block| block["time_range"] == "1450-1455")
        .expect("new READ block");
    assert_eq!(recorded["roles"], serde_json::json!(["recorded"]));
    assert_eq!(recorded["created"], true);
    assert_eq!(
        pomodoro_body(&day_text(&day)),
        concat!(
            "## Pomodoros\n",
            "- [x] (**1450-1455** [t:: 5m]) — READ\n",
            "  - 🍅 ~~[[sase#^read]]~~\n",
            "    - Keep this note\n",
            "- [ ] () — READ\n",
            "  - [[sase#^other]]\n",
        ),
    );
}

#[test]
fn zero_consumes_the_placeholder() {
    let (_t, vault, day) = open_vault("bob-cli-took-zero");
    let value = run_json(&vault, &day, &["-T", "0"], &["!sase:fix-flaky"]);
    assert_eq!(value["took"]["answer"], "0");
    assert_eq!(value["took"]["outcome"], "skipped");
    assert_eq!(value["took"]["disposition"], "consumed");
    assert!(value["took"].get("row").is_none(), "{value}");
    assert_eq!(value["took"]["source"]["removed"], true);
    assert_eq!(day_text(&day), "## Pomodoros\n");
    let (_h, hv, hd) = open_vault("bob-cli-took-zero-human");
    let human =
        stdout(&run_capture(&hv, &hd, &["-T", "0"], &["!sase:fix-flaky"]));
    assert!(human.contains("Done · no session"), "{human}");
}

#[test]
fn without_took_json_omits_the_field() {
    let (_t, vault, day) = open_vault("bob-cli-took-omitted");
    let value = run_json(&vault, &day, &[], &["!sase:fix-flaky"]);
    assert_eq!(value["ok"], true);
    assert_eq!(value["kind"], "task_complete");
    assert!(
        value.get("took").is_none(),
        "ordinary ! JSON must omit took: {value}"
    );
    let encoded = serde_json::to_string(&value).expect("encode");
    assert!(
        !encoded.contains("\"took\""),
        "byte-identical without -T: {encoded}"
    );
}

#[test]
fn dry_run_previews_the_write_and_leaves_the_vault() {
    let (_t, vault, day) = open_vault("bob-cli-took-dry");
    let before_day = day_text(&day);
    let before_note = note_text(&vault, "sase.md");
    let dry = run_json(
        &vault,
        &day,
        &["--dry-run", "-T", "1"],
        &["!sase:fix-flaky"],
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["took"]["outcome"], "recorded");
    assert_eq!(day_text(&day), before_day);
    assert_eq!(note_text(&vault, "sase.md"), before_note);
}

#[test]
fn sole_link_matches_equivalent_x_capture_and_assemble_golden() {
    let (_t, vault, day) = golden_vault("bob-cli-took-golden-t");
    run_json(
        &vault,
        &day,
        &["-T", "1"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert_eq!(
        pomodoro_body(&day_text(&day)),
        GOLDEN_DAY_AFTER,
        "Pomodoros section must match assemble sole_link_removes_source"
    );

    let (_tx, xv, xd) = golden_vault("bob-cli-took-golden-x");
    run_json(&xv, &xd, &[], &["x=1read=!1"]);
    let x_body = pomodoro_body(&day_text(&xd)).replace(
        "  - ~~[[dev#^ref-claude-reset-support-request]]~~",
        "  - 🍅 ~~[[dev#^ref-claude-reset-support-request]]~~",
    );
    assert_eq!(
        x_body,
        pomodoro_body(&day_text(&day)),
        "-T 1 matches x=1read=!1 except the identity tomato on the moved link"
    );
}

#[test]
fn expect_past_windows_honors_the_took_window() {
    let (_t0, v0, d0) = open_vault("bob-cli-took-expect-ok");
    let (status, value) = run_raw(
        &v0,
        &d0,
        &["-T", "1", "--expect-past-windows", "1450-1455"],
        &["!sase:fix-flaky"],
    );
    assert!(status.success(), "{value}");
    assert_eq!(value["took"]["row"]["window"], "1450-1455");

    let (_t1, v1, d1) = open_vault("bob-cli-took-expect-stale");
    let before = day_text(&d1);
    let (status, value) = run_raw(
        &v1,
        &d1,
        &["-T", "1", "--expect-past-windows", "1400-1405"],
        &["!sase:fix-flaky"],
    );
    assert!(!status.success(), "expected stale refusal: {value}");
    assert_eq!(status.code(), Some(1));
    assert_eq!(value["code"], "pomodoro_past_windows_changed");
    assert!(
        value["error"]
            .as_str()
            .unwrap_or_default()
            .contains("your timeline changed since the preview"),
        "{value}"
    );
    assert_eq!(day_text(&d1), before);
}

#[test]
fn refusals_write_nothing() {
    let (_t, vault, day) = open_vault("bob-cli-took-needs-close");
    let before_day = day_text(&day);
    let (status, value) = run_raw(&vault, &day, &["-T", "1"], &["buy milk"]);
    assert!(!status.success(), "{value}");
    assert_eq!(status.code(), Some(2));
    assert_eq!(value["code"], "took_needs_close");
    assert_eq!(day_text(&day), before_day);

    let (_ta, va, da) = took_vault(
        "bob-cli-took-ambiguous",
        concat!("- [*] #task First ^a\n", "- [*] #task Second ^b\n",),
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^a]]\n",
            "- [ ] () — FIX\n",
            "  - [[sase#^b]]\n",
        ),
    );
    let before = day_text(&da);
    let (status, value) =
        run_raw(&va, &da, &["-T", "1"], &["!sase:a\n\n!sase:b"]);
    assert!(!status.success(), "{value}");
    assert_eq!(status.code(), Some(1));
    assert_eq!(value["code"], "took_ambiguous");
    assert_eq!(day_text(&da), before);

    let (_tm, vm, dm) = open_vault("bob-cli-took-malformed");
    let (status, value) =
        run_raw(&vm, &dm, &["-T", "1,2"], &["!sase:fix-flaky"]);
    assert!(!status.success(), "{value}");
    assert_eq!(status.code(), Some(2));
    assert!(value.get("code").is_none(), "{value}");
    assert_eq!(value["error"], TEACHING);
}

#[test]
fn flag_guard_accepts_short_and_long() {
    let (_ts, vs, ds) = open_vault("bob-cli-took-flag-guard-short");
    let short = run_json(&vs, &ds, &["-T", "0"], &["!sase:fix-flaky"]);
    assert_eq!(short["ok"], true);
    assert_eq!(short["took"]["answer"], "0");

    let (_tl, vl, dl) = open_vault("bob-cli-took-flag-guard-long");
    let long = run_json(&vl, &dl, &["--took", "0"], &["!sase:fix-flaky"]);
    assert_eq!(long["ok"], true);
    assert_eq!(long["took"]["answer"], "0");

    let rejected = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vl)
        .arg("-f")
        .arg("json")
        .arg("--took-x")
        .arg("--")
        .arg("hello")
        .env("BOB_DAY_FILE", &dl)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture with unknown flag");
    assert_eq!(
        rejected.status.code(),
        Some(2),
        "{}",
        format_output(&rejected)
    );
    let json: serde_json::Value =
        serde_json::from_str(stdout(&rejected).trim()).expect("JSON");
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"], "unexpected argument '--took-x' found");
}

#[test]
fn not_applicable_carries_reason() {
    let (_tr, vr, dr) = took_vault(
        "bob-cli-took-running",
        "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] (**1400-1430**) — CAPTURE\n",
            "  - [[sase#^other]]\n",
            "- [ ] () — READ\n",
            "  - [[sase#^fix-flaky]]\n",
        ),
    );
    write_file(
        &vr.join("sase.md"),
        concat!(
            "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
            "- [*] #task Other live ^other\n",
        ),
    );
    let before = day_text(&dr);
    let (status, value) = run_raw(&vr, &dr, &["-T", "1"], &["!sase:fix-flaky"]);
    assert!(!status.success(), "{value}");
    assert_eq!(status.code(), Some(1));
    assert_eq!(value["code"], "took_not_applicable");
    assert_eq!(value["reason"], "running_session");
    assert_eq!(day_text(&dr), before);

    let (_tn, vn, dn) = open_vault("bob-cli-took-no-link");
    write_file(&dn, "## Pomodoros\n- [ ] () — READ\n  - [[sase#^other]]\n");
    write_file(
        &vn.join("sase.md"),
        concat!(
            "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
            "- [*] #task Other live ^other\n",
        ),
    );
    let (status, value) = run_raw(&vn, &dn, &["-T", "1"], &["!sase:fix-flaky"]);
    assert!(!status.success(), "{value}");
    assert_eq!(value["code"], "took_not_applicable");
    assert_eq!(value["reason"], "no_placeholder_link");

    let (_td, vd, dd) = took_vault(
        "bob-cli-took-dup",
        "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^fix-flaky]]\n",
            "- [ ] () — FIX\n",
            "  - [[sase#^fix-flaky]]\n",
        ),
    );
    let (status, value) = run_raw(&vd, &dd, &["-T", "1"], &["!sase:fix-flaky"]);
    assert!(!status.success(), "{value}");
    assert_eq!(value["code"], "took_not_applicable");
    assert_eq!(value["reason"], "duplicate_link");

    let (_tt, vt, dt) = took_vault(
        "bob-cli-took-not-today",
        "- [x] #task Fix flaky gkeep test [completion:: 2026-12-15] ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] () — READ\n",
            "  - [[sase#^fix-flaky]]\n",
        ),
    );
    let (status, value) = run_raw(&vt, &dt, &["-T", "1"], &["!sase:fix-flaky"]);
    assert!(!status.success(), "{value}");
    assert_eq!(value["code"], "took_not_applicable");
    assert_eq!(value["reason"], "not_today");
}

#[test]
fn standalone_took_offers_gap_note_with_x_parity() {
    let (_t, vault, day) = golden_vault("bob-cli-took-gap-open");
    let value = run_json(
        &vault,
        &day,
        &["-T", "1"],
        &["!dev:ref-claude-reset-support-request"],
    );
    let gap = &value["gap_note"];
    assert_eq!(gap["offer"]["pin"], "1355", "{value}");
    assert_eq!(gap["offer"]["start"], "13:55", "{value}");
    assert_eq!(gap["offer"]["end"], "14:50", "{value}");
    assert_eq!(gap["offer"]["minutes"], 55, "{value}");
    assert_eq!(gap["offer"]["open"], false, "{value}");
    assert!(gap["written"].is_null(), "{value}");
    assert!(
        gap["offer"]["display"]["hint"]
            .as_str()
            .unwrap_or_default()
            .contains("bob gaps note"),
        "{value}"
    );

    let (_h, hv, hd) = golden_vault("bob-cli-took-gap-human");
    let human = stdout(&run_capture(
        &hv,
        &hd,
        &["-T", "1"],
        &["!dev:ref-claude-reset-support-request"],
    ));
    assert!(human.contains("bob gaps note"), "{human}");
}

#[test]
fn already_done_took_offers_same_gap_note() {
    let temp = TempDir::new("bob-cli-took-gap-already");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("dev.md"),
        "- [x] Read Claude reset support request [completion:: 2026-12-16] #task ^ref-claude-reset-support-request\n",
    );
    let day = write_day(&vault, GOLDEN_DAY_BEFORE);
    let value = run_json(
        &vault,
        &day,
        &["-T", "1"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert_eq!(value["task_complete"]["action"], "already_done");
    let gap = &value["gap_note"];
    assert_eq!(gap["offer"]["pin"], "1355", "{value}");
    assert_eq!(gap["offer"]["start"], "13:55", "{value}");
    assert_eq!(gap["offer"]["end"], "14:50", "{value}");
    assert_eq!(gap["offer"]["minutes"], 55, "{value}");
    assert_eq!(gap["offer"]["open"], false, "{value}");
}

#[test]
fn took_gap_note_write_clears_offer() {
    let (_t, vault, day) = golden_vault("bob-cli-took-gap-write");
    let value = run_json(
        &vault,
        &day,
        &["-T", "1", "-g", "lunch"],
        &["!dev:ref-claude-reset-support-request"],
    );
    let gap = &value["gap_note"];
    assert!(gap["offer"].is_null(), "{value}");
    assert_eq!(gap["written"]["at"], "13:55", "{value}");
    assert_eq!(gap["written"]["text"], "lunch", "{value}");
    let after = day_text(&day);
    assert!(after.contains("## Gaps"), "{after}");
    assert!(after.contains("- **1355** lunch"), "{after}");
}

#[test]
fn took_zero_stays_silent_on_noteworthy_gap() {
    let (_t, vault, day) = golden_vault("bob-cli-took-gap-zero");
    let value = run_json(
        &vault,
        &day,
        &["-T", "0"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert!(
        value.get("gap_note").is_none(),
        "placed -T 0 must stay silent: {value}"
    );
}

#[test]
fn placed_took_stays_silent() {
    let (_t, vault, day) = golden_vault("bob-cli-took-gap-placed");
    let value = run_json(
        &vault,
        &day,
        &["-T", "1~"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert!(
        value.get("gap_note").is_none(),
        "placed -T 1~ must stay silent: {value}"
    );

    let (_t2, vault2, day2) = golden_vault("bob-cli-took-gap-placed-clock");
    let value2 = run_json(
        &vault2,
        &day2,
        &["-T", "1~1245"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert!(
        value2.get("gap_note").is_none(),
        "placed -T 1~1245 must stay silent: {value2}"
    );
}

#[test]
fn dry_run_took_omits_gap_note() {
    let (_t, vault, day) = golden_vault("bob-cli-took-gap-dry");
    let value = run_json(
        &vault,
        &day,
        &["--dry-run", "-T", "1"],
        &["!dev:ref-claude-reset-support-request"],
    );
    assert!(
        value.get("gap_note").is_none(),
        "--dry-run -T 1 must omit gap_note: {value}"
    );
}
