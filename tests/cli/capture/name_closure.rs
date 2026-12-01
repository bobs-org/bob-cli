//! User-authored Pomodoro names mint only from configured types.

use crate::support::*;
use serde_json::Value;
use std::path::Path;

fn write_vocab(config: &Path) {
    write_file(
        config,
        concat!(
            "plan:\n",
            "themes:\n  BUILD: yellow\n  PLAN: blue\n  READ: green\n",
            "properties:\n",
            "  - name: scheduled\n",
            "    values: date\n",
            "  - name: dependsOn\n",
            "    values: local_task_id\n",
            "  - name: priority\n",
            "    values: priority\n",
            "    schedules: scheduled\n",
            "    levels:\n",
            "      - label: P1\n",
            "        value: high\n",
            "        min_days: 2\n",
            "        max_days: 7\n",
        ),
    );
}

fn capture_cmd(
    vault: &Path,
    day_file: &Path,
    config: &Path,
    args: &[&str],
) -> std::process::Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(vault).args([
        "--dry-run",
        "--no-clip",
        "-f",
        "json",
    ]);
    for arg in args {
        command.arg("--").arg(arg);
    }
    command
        .env("BOB_DIR", vault)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", "2026-10-24 08:00:00")
        .env("BOB_CONFIG_FILE", config)
        .env("BOB_PRIORITY_ROLL_SEED", "1")
        .env("XDG_CACHE_HOME", vault.join("cache"))
        .output()
        .expect("run capture")
}

fn capture_ok(
    vault: &Path,
    day_file: &Path,
    config: &Path,
    args: &[&str],
) -> Value {
    let output = capture_cmd(vault, day_file, config, args);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn capture_refused(
    vault: &Path,
    day_file: &Path,
    config: &Path,
    args: &[&str],
) -> Value {
    let output = capture_cmd(vault, day_file, config, args);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "pomodoro_name_not_configured", "{json}");
    json
}

fn fixture(
    name: &str,
) -> (
    TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    let day_file = vault.join("2026/20261024.md");
    write_capture_task_settings(&vault);
    write_vocab(&config);
    write_file(&vault.join("sase.md"), "- [ ] #task Work ^foo1\n");
    (temp, vault, config, day_file)
}

#[test]
fn configured_vocab_refuses_non_type_mints_and_accepts_composites() {
    let (_temp, vault, config, day_file) =
        fixture("bob-cli-name-closure-refuse");
    write_file(&day_file, "## Pomodoros\n- [x] () — SNACK\n");

    capture_refused(&vault, &day_file, &config, &["=snack"]);
    capture_refused(&vault, &day_file, &config, &[r#"=#"SNACK""#]);
    capture_refused(&vault, &day_file, &config, &["=LATER"]);
    capture_refused(&vault, &day_file, &config, &["x=snack"]);
    capture_refused(&vault, &day_file, &config, &["@sase:foo1#snack"]);

    let composite = capture_ok(&vault, &day_file, &config, &["=BUILD+READ"]);
    assert_eq!(composite["ok"], true, "{composite}");
}

#[test]
fn configured_vocab_still_selects_open_legacy_and_works_without_types() {
    let (_temp, vault, config, day_file) =
        fixture("bob-cli-name-closure-select");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] (**0800-0825** [t:: 25m]) — SNACK\n\t- [[sase#^foo1]]\n",
    );

    let selected =
        capture_ok(&vault, &day_file, &config, &["@sase:foo1#snack"]);
    assert_eq!(selected["ok"], true, "{selected}");

    let none = _temp.path().join("none.yml");
    write_file(&none, "plan:\n");
    let unconfigured = capture_ok(&vault, &day_file, &none, &["=CHORE"]);
    assert_eq!(unconfigured["ok"], true, "{unconfigured}");
}
