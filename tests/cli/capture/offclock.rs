//! Capture `%o:off`: tag a new task off-clock, byte-identical to a trailing
//! `#off`.

use crate::support::*;
use std::fs;

fn offclock_vault(name: &str) -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    // Snooze (%z) and Pomodoro links need today's ledger.
    fs::create_dir_all(vault.join("2026")).expect("2026 dir");
    fs::write(
        vault.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    (temp, vault)
}

fn normalize_dates(value: &str) -> String {
    let out = value.to_string();
    let mut result = String::new();
    let mut chars = out.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            let mut run = c.to_string();
            while chars
                .peek()
                .is_some_and(|p| p.is_ascii_digit() || *p == '-')
            {
                run.push(chars.next().unwrap());
            }
            // Replace YYYY-MM-DD with DATE.
            if run.len() == 10
                && run.chars().nth(4) == Some('-')
                && run.chars().nth(7) == Some('-')
                && run[..4].chars().all(|d| d.is_ascii_digit())
            {
                result.push_str("DATE");
            } else {
                result.push_str(&run);
            }
        } else {
            result.push(c);
        }
    }
    result
}

fn dry_json(vault: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let mut cmd = bob_command();
    cmd.arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--dry-run")
        .arg("-f")
        .arg("json")
        .arg("--");
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd
        .env("BOB_NOW", "2026-11-30 10:00:00")
        .output()
        .expect("dry run");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("dry JSON")
}

fn real_json(vault: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let mut cmd = bob_command();
    cmd.arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--");
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd
        .env("BOB_NOW", "2026-11-30 10:00:00")
        .output()
        .expect("real capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn fail(vault: &std::path::Path, args: &[&str]) -> String {
    let mut cmd = bob_command();
    cmd.arg("capture").arg("-b").arg(vault).arg("--");
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd
        .env("BOB_NOW", "2026-11-30 10:00:00")
        .output()
        .expect("run capture");
    assert!(
        !output.status.success(),
        "expected failure: {}",
        format_output(&output)
    );
    format_output(&output)
}

fn parse_json(raw: &str) -> serde_json::Value {
    let mut cmd = bob_command();
    cmd.arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .env("BOB_NOW", "2026-11-30 10:00:00");
    let output = cmd.output().expect("capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("parse JSON")
}

fn assert_parity(draft_off: &str, draft_hash: &str) {
    let (_t1, v1) = offclock_vault("bob-cli-offclock-parity-a");
    let (_t2, v2) = offclock_vault("bob-cli-offclock-parity-b");
    // Dependency/relation modifiers need an existing target; Blocked
    // statuses need current Tasks settings.
    for v in [&v1, &v2] {
        fs::write(v.join("cash.md"), "# Tasks\n- [ ] #task Bench ^bench\n")
            .expect("cash note");
        crate::support::write_blocked_tasks_settings(v);
    }
    let a = dry_json(&v1, &[draft_off]);
    let b = dry_json(&v2, &[draft_hash]);
    assert_eq!(a["text"], b["text"], "{draft_off} vs {draft_hash}");
    // Priority rolls use a random window; normalize calendar dates so %p
    // parity compares structure, not the rolled day.
    let at = normalize_dates(a["task_line"].as_str().unwrap());
    let bt = normalize_dates(b["task_line"].as_str().unwrap());
    assert_eq!(at, bt, "{draft_off} vs {draft_hash}");
    // Real write postimage parity (also date-normalized for %p rolls).
    let ra = real_json(&v1, &[draft_off]);
    let rb = real_json(&v2, &[draft_hash]);
    let ta = ra["relative_target"].as_str().unwrap();
    let tb = rb["relative_target"].as_str().unwrap();
    let pa = fs::read_to_string(v1.join(ta)).expect("read a");
    let pb = fs::read_to_string(v2.join(tb)).expect("read b");
    assert_eq!(
        normalize_dates(&pa),
        normalize_dates(&pb),
        "{draft_off} vs {draft_hash}"
    );
}

#[test]
fn offclock_parity_plain_and_edges() {
    assert_parity("Walk the dog %o:off", "Walk the dog #off");
    assert_parity("%o:off Walk the dog", "Walk the dog #off");
    assert_parity("Walk the dog %o:off @work", "Walk the dog #off @work");
    assert_parity("%o:off Lunch @love^lunch %s2", "Lunch #off @love^lunch %s2");
}

#[test]
fn offclock_parity_markers_and_modifiers() {
    assert_parity("Fix sink %o:off @work^id", "Fix sink #off @work^id");
    // Trailing #off after another directive breaks that directive's edge;
    // put #off/%o:off before it so both parse.
    assert_parity("File taxes %o:off %s3", "File taxes #off %s3");
    assert_parity("Later %o:off %z1530", "Later #off %z1530");
    assert_parity("Fresh %o:off %f", "Fresh #off %f");
    assert_parity("Ready %o:off %f0", "Ready #off %f0");
    assert_parity("Blocked %o:off &cash:bench", "Blocked #off &cash:bench");
    assert_parity("Target %o:off *cash:bench", "Target #off *cash:bench");
    assert_parity("Rel %o:off ~cash:bench", "Rel #off ~cash:bench");
    assert_parity("%o:off New target @inbox", "New target #off @inbox");
}

#[test]
fn offclock_parity_priority_needs_config() {
    // %p parity requires priority levels; provide them.
    let temp = TempDir::new("bob-cli-offclock-priority");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(vault.join("2026")).expect("2026");
    fs::write(
        vault.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day");
    let config = temp.path().join("config.yml");
    crate::support::write_file(
        &config,
        "properties:\n  - name: Priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: Urgent\n        value: high\n        min_days: 1\n        max_days: 2\n      - label: Later\n        value: low\n        min_days: 4\n        max_days: 8\n",
    );
    let run = |draft: &str| {
        let mut cmd = crate::support::bob_command();
        cmd.arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("--dry-run")
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", "2026-11-30 10:00:00");
        let out = cmd.output().expect("capture");
        crate::support::assert_success(&out);
        serde_json::from_str::<serde_json::Value>(
            crate::support::stdout(&out).trim(),
        )
        .expect("json")
    };
    let a = run("Urgent %o:off %p2");
    let b = run("Urgent #off %p2");
    assert_eq!(a["text"], b["text"]);
    let at = normalize_dates(a["task_line"].as_str().unwrap());
    let bt = normalize_dates(b["task_line"].as_str().unwrap());
    assert_eq!(at, bt);
}

#[test]
fn offclock_parity_type_marker_needs_config() {
    // #type parity requires a configured vocabulary.
    let temp = TempDir::new("bob-cli-offclock-type");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let config = temp.path().join("config.yml");
    crate::support::write_file(&config, "plan:\ntypes:\n  FIX: blue\n");
    let run = |draft: &str| {
        let mut cmd = crate::support::bob_command();
        cmd.arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("--dry-run")
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", "2026-11-30 10:00:00");
        let out = cmd.output().expect("capture");
        crate::support::assert_success(&out);
        serde_json::from_str::<serde_json::Value>(
            crate::support::stdout(&out).trim(),
        )
        .expect("json")
    };
    let a = run("Fix it #fix %o:off");
    let b = run("Fix it #fix #off");
    assert_eq!(a["task_line"], b["task_line"]);
    assert_eq!(a["text"], b["text"]);
}

#[test]
fn offclock_parity_pomodoro_link_and_template() {
    // Pomodoro links need today's ledger; create it for parity.
    let (_tp, vp) = offclock_vault("bob-cli-offclock-pomo-parity");
    fs::create_dir_all(vp.join("2026")).expect("2026 dir");
    fs::write(
        vp.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    let a = dry_json(&vp, &["Walk the dog %o:off @dev:walk"]);
    // Typed #off before the route parses; trailing #off would swallow it.
    let b = dry_json(&vp, &["Walk the dog #off @dev:walk"]);
    assert_eq!(a["task_line"], b["task_line"]);
    assert_eq!(a["text"], b["text"]);
    // List bullets: only the marked bullet gains #off.
    let (_temp, vault) = offclock_vault("bob-cli-offclock-list");
    let json = dry_json(&vault, &["@work\n- first %o:off\n- second"]);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    // A trailing tag opens the Tasks suffix, so the birth companion lands
    // left of `#off` (docs/freshness.md §3).
    assert_eq!(
        captures[0]["task_line"],
        "- [ ] #task first [created_at:: 2026-11-30T10:00] #off \
         [created::2026-11-30]",
        "{json}"
    );
    assert!(
        !captures[1]["task_line"].as_str().unwrap().contains("#off"),
        "{json}"
    );
    // Template rows share the tag.
    let (_t2, v2) = offclock_vault("bob-cli-offclock-template");
    let tpl = dry_json(&v2, &["Fix {0} %t %o:off\n\nsink\ndoor"]);
    assert!(tpl["ok"].as_bool().unwrap_or(false), "{tpl}");
}

#[test]
fn offclock_refusals_shape_and_project() {
    let (_temp, vault) = offclock_vault("bob-cli-offclock-refuse");
    // Existing-task item.
    let out = fail(&vault, &["@cash:bench %o:off"]);
    assert!(
        out.contains("%o:off") && out.contains("existing task"),
        "{out}"
    );
    // Note bullet with text refuses as a non-task writer.
    let out = fail(&vault, &["@work#notes Note text %o:off"]);
    assert!(out.contains("%o:off"), "{out}");
    // Transfer refuses (generic transfer copy, not %o:off-specific).
    let out = fail(&vault, &["@a+x > @b %o:off"]);
    assert!(!out.is_empty(), "transfer should refuse");
    // New-project capture refuses with project copy (via stdin, like
    // real project creation, with a parent area and day file).
    {
        let temp2 = TempDir::new("bob-cli-offclock-project");
        let v2 = temp2.path().join("vault");
        fs::create_dir_all(&v2).expect("vault");
        fs::create_dir_all(v2.join("2026")).expect("2026");
        let day = v2.join("2026").join("20261130.md");
        fs::write(&day, "## Pomodoros\n- [ ] () — WORK\n").expect("day");
        crate::support::write_file(
            &v2.join("cash.md"),
            "---\ntype: \"[[area]]\"\n---\n",
        );
        let input =
            "%o:off Finish the exit packet @cash:goog-exit@\n- Draft the memo\n";
        let mut cmd = crate::support::bob_command();
        cmd.arg("capture")
            .arg("-b")
            .arg(&v2)
            .arg("-f")
            .arg("json")
            .arg("--")
            .env("BOB_DAY_FILE", &day)
            .env("BOB_NOW", "2026-11-30 10:00:00");
        let output = crate::support::run_with_stdin(&mut cmd, input);
        assert!(
            !output.status.success(),
            "project with %o:off should refuse"
        );
        let text = crate::support::format_output(&output);
        assert!(text.contains("offclock: true"), "{text}");
    }
    // Child note line (nested child with %o:off refuses).
    let out = fail(&vault, &["@work\n- parent task\n  - child note %o:off"]);
    assert!(out.contains("task's line"), "{out}");
    // List header.
    let out = fail(&vault, &["@work %o:off\n- a\n- b"]);
    assert!(!out.is_empty(), "list header should refuse");
}

#[test]
fn offclock_refusals_duplicates_and_conflicts() {
    let (_temp, vault) = offclock_vault("bob-cli-offclock-dup");
    // Same-line duplicate uses the duplicate-marker copy.
    let out = fail(&vault, &["Walk %o:off %o:off"]);
    assert!(out.contains("directive (%o:off)"), "{out}");
    for draft in ["Walk #off %o:off", "%o:off Walk #off"] {
        let out = fail(&vault, &[draft]);
        assert!(out.contains("keep one"), "{draft}: {out}");
    }
    for draft in [
        "Walk #offclock %o:off",
        "%o:off Walk #off-clock",
        "Walk #untracked %o:off",
    ] {
        let out = fail(&vault, &[draft]);
        assert!(out.contains("keep one"), "{draft}: {out}");
    }
    for draft in ["Walk #on %o:off", "%o:off Walk #on"] {
        let out = fail(&vault, &[draft]);
        assert!(
            out.contains("#on") && out.contains("keep one"),
            "{draft}: {out}"
        );
    }
}

#[test]
fn offclock_malformed_forms_refuse_with_rewrite() {
    // Malformed spellings of `%o:off` teach the directive with a rewrite.
    for (token, code) in [
        ("%off", "unknown_directive"),
        ("%oOff", "unknown_directive"),
        ("%o:#off", "unknown_directive"),
        ("%o;off", "unknown_directive"),
        ("%o:offclock", "tag_bob_owned"),
        ("%o:off-clock", "tag_bob_owned"),
        ("%o:untracked", "tag_bob_owned"),
    ] {
        let value = parse_json(&format!("Walk {token}"));
        let diags =
            value["diagnostics"].as_array().cloned().unwrap_or_default();
        assert!(diags.iter().any(|d| d["code"] == code), "{token}: {value}");
        let rewrite = diags
            .iter()
            .find_map(|d| d["rewrite"].as_object())
            .expect("rewrite");
        assert_eq!(rewrite["replacement"], "%o:off", "{token}: {value}");
        let spans = value["spans"].as_array().cloned().unwrap_or_default();
        assert!(
            spans.iter().any(|s| s["kind"] == "task_tag_sigil"),
            "{token}: {value}"
        );
    }
    // `%on` teaches `%o:on`; `%o1` and `%ox` name no tag, so no rewrite.
    let value = parse_json("Walk %on");
    assert_eq!(
        value["diagnostics"][0]["rewrite"]["replacement"], "%o:on",
        "{value}"
    );
    for token in ["%o1", "%ox"] {
        let value = parse_json(&format!("Walk {token}"));
        assert_eq!(
            value["diagnostics"][0]["message"],
            format!("`{token}` is invalid: write `%o:<tag>`"),
            "{value}"
        );
        assert!(value["diagnostics"][0].get("rewrite").is_none(), "{value}");
    }
    // %O is unknown.
    let value = parse_json("Walk %O");
    assert_eq!(value["grammar"], 63);
    assert_eq!(value["diagnostics"][0]["code"], "unknown_directive");
    // \%o:off stays literal, mid-line stays prose, %o:off alone errors.
    let lit =
        dry_json(&offclock_vault("bob-cli-offclock-lit").1, &["Fix \\%o:off"]);
    assert!(
        lit["task_line"].as_str().unwrap().contains("%o:off"),
        "{lit}"
    );
    let (_t, v) = offclock_vault("bob-cli-offclock-mid");
    let mid = dry_json(&v, &["Walk %o:off the dog"]);
    assert!(
        !mid["task_line"].as_str().unwrap().contains("#off"),
        "{mid}"
    );
    let (_t2, v2) = offclock_vault("bob-cli-offclock-alone");
    let out = fail(&v2, &["%o:off"]);
    assert!(!out.is_empty(), "a lone %o:off should refuse");
}

#[test]
fn offclock_grammar_and_spans() {
    let value = parse_json("Walk the dog %o:off");
    assert_eq!(value["grammar"], 63);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 13, "end": 16, "kind": "task_tag_sigil"},
            {"start": 16, "end": 19, "kind": "task_tag", "tag": "#off"},
        ]),
        "{value}"
    );
    assert_eq!(value["body"], "Walk the dog");
    // Registry copy lists %o:<tag>.
    let (_t, v) = offclock_vault("bob-cli-offclock-reg");
    let out = fail(&v, &["Walk %x"]);
    assert!(out.contains("`%o:<tag>`"), "{out}");
}

#[test]
fn offclock_clock_effect_tag_wins_note_default() {
    // In an offclock:false area the %o:off task still resolves off-clock by tag.
    let (_temp, vault) = offclock_vault("bob-cli-offclock-area");
    fs::create_dir_all(vault.join("areas")).expect("areas");
    fs::write(
        vault.join("areas").join("gym.md"),
        "---\noffclock: false\n---\n# Gym\n",
    )
    .expect("area note");
    let json = dry_json(&vault, &["Work out @gym %o:off"]);
    assert!(
        json["task_line"].as_str().unwrap().contains("#off"),
        "{json}"
    );
    // Pomodoro-linked %o:off task carries #off so its session stays off the clock.
    let (_t2, v2) = offclock_vault("bob-cli-offclock-pomo");
    fs::create_dir_all(v2.join("2026")).expect("2026 dir");
    fs::write(
        v2.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    let linked = dry_json(&v2, &["Walk the dog %o:off @dev:walk"]);
    assert!(
        linked["task_line"].as_str().unwrap().contains("#off"),
        "{linked}"
    );
}
