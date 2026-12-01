//! CLI parity and transaction coverage for `bob task relate`.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::support::*;

const NOW: &str = "2026-11-02 10:20:00";

fn setup(temp: &TempDir, name: &str) -> (PathBuf, PathBuf) {
    let vault = temp.path().join(name);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source one ^src1\n- [ ] #task Source two ^src2\n",
    );
    write_file(
        &vault.join("target.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target ^tgt\n",
    );
    write_blocked_tasks_settings(&vault);
    let day = vault.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] Unrelated placeholder\n");
    (vault, day)
}

fn relate_command(temp: &TempDir, vault: &Path, args: &[&str]) -> Command {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    let mut command = bob_command();
    command
        .args(["task", "relate"])
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_CONFIG_FILE", vault.join("config.yml"))
        .env("BOB_NOW", NOW)
        .env("HOME", home)
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1");
    command
}

fn run_relate(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    relate_command(temp, vault, args)
        .output()
        .unwrap_or_else(|error| panic!("run bob task relate {args:?}: {error}"))
}

fn parse_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("parse relate JSON: {error}\n{}", format_output(output))
    })
}

fn markdown_tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, current: &Path, files: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(current).expect("read vault directory") {
            let entry = entry.expect("read vault entry");
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, files);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "md")
            {
                let relative =
                    path.strip_prefix(root).expect("vault-relative path");
                files.insert(
                    relative.display().to_string(),
                    fs::read_to_string(&path).expect("read Markdown file"),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files
}

fn capture_batch(
    vault: &Path,
    day: &Path,
    drafts: &[&str],
) -> serde_json::Value {
    capture_json_dry_run_matches_real(vault, day, NOW, drafts)
}

fn capture_rows(json: &serde_json::Value, key: &str) -> Vec<serde_json::Value> {
    if json.get("captures").is_none() {
        return json
            .get(key)
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
    }
    json.get("captures")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get(key).and_then(serde_json::Value::as_array))
        .flatten()
        .cloned()
        .collect()
}

fn capture_live_config(
    vault: &Path,
    day: &Path,
    config: &Path,
    draft: &str,
) -> serde_json::Value {
    let output = bob_command()
        .args(["capture", "-f", "json", "-b"])
        .arg(vault)
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .output()
        .expect("run capture against parity vault");
    assert_success(&output);
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("parse capture JSON: {error}\n{}", format_output(&output))
    })
}

#[test]
fn help_is_a_capability_probe_and_lists_the_public_options() {
    let temp = TempDir::new("bob-task-relate-help");
    let vault = temp.path().join("unused");
    let output = run_relate(&temp, &vault, &["--help"]);
    assert_success(&output);
    let help = stdout(&output);
    for option in [
        "-d, --dry-run",
        "-f, --format",
        "-h, --help",
        "-l, --label",
        "-o, --offline",
        "-p, --pull-in",
        "-r, --retry-timeout",
        "-t, --to",
    ] {
        assert!(help.contains(option), "missing {option} in:\n{help}");
    }
}

#[test]
fn multi_source_live_writes_match_capture_rows_and_note_tree() {
    let temp = TempDir::new("bob-task-relate-capture-parity");
    let (relate_vault, _) = setup(&temp, "relate-vault");
    let (capture_vault, day) = setup(&temp, "capture-vault");

    let relate = run_relate(
        &temp,
        &relate_vault,
        &[
            "--offline",
            "--format",
            "json",
            "--to",
            "target:tgt",
            "source:src1",
            "source:src2",
        ],
    );
    assert_eq!(relate.status.code(), Some(0), "{}", format_output(&relate));
    let relate_json = parse_json(&relate);
    assert_eq!(relate_json["schema_version"], 1);
    assert_eq!(relate_json["ok"], true);
    assert_eq!(relate_json["mode"], "not_a_worktree");

    let capture = capture_batch(
        &capture_vault,
        &day,
        &["@source+src1 ~target:tgt\n\n@source+src2 ~target:tgt"],
    );
    for key in [
        "relation_updates",
        "relation_cancels",
        "relation_completes",
        "merges",
    ] {
        let captured_rows = capture_rows(&capture, key);
        assert_eq!(
            relate_json[key]
                .as_array()
                .expect("stable relate array")
                .as_slice(),
            captured_rows.as_slice(),
            "{key}: {relate_json}\n{capture}"
        );
    }
    assert_eq!(relate_json["pull_in"], capture["pull_in"]);
    assert_eq!(markdown_tree(&relate_vault), markdown_tree(&capture_vault));
    assert_eq!(
        relate_json["relation_updates"][0]["source"]["block_id"],
        "src1"
    );
    assert_eq!(
        relate_json["relation_updates"][1]["source"]["block_id"],
        "src2"
    );
}

#[test]
fn dry_run_and_endpoint_refusals_leave_the_vault_untouched() {
    let temp = TempDir::new("bob-task-relate-dry-run");
    let (vault, _) = setup(&temp, "vault");
    let before = markdown_tree(&vault);
    let dry = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_eq!(dry.status.code(), Some(0), "{}", format_output(&dry));
    let dry_json = parse_json(&dry);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["relation_updates"].as_array().unwrap().len(), 1);
    assert_eq!(markdown_tree(&vault), before);
    assert!(
        !temp.path().join("bob_sync.lock").exists(),
        "dry-run must bypass the maintenance lock"
    );

    let wikilinks = run_relate(
        &temp,
        &vault,
        &[
            "--dry-run",
            "-f",
            "json",
            "--pull-in",
            "none",
            "--to",
            "[[target#^tgt]]",
            "[[source#^src1]]",
        ],
    );
    assert_eq!(
        wikilinks.status.code(),
        Some(0),
        "{}",
        format_output(&wikilinks)
    );
    assert_eq!(
        parse_json(&wikilinks)["relation_updates"][0]["source"]["block_id"],
        "src1"
    );
    assert_eq!(markdown_tree(&vault), before);

    let idless = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "-t", "target", "source:src1"],
    );
    assert_eq!(idless.status.code(), Some(1), "{}", format_output(&idless));
    let idless_json = parse_json(&idless);
    assert_eq!(idless_json["error"]["code"], "relate_missing_block_id");
    for key in [
        "relation_updates",
        "relation_cancels",
        "relation_completes",
        "merges",
    ] {
        assert_eq!(idless_json[key], serde_json::json!([]));
    }
    assert_eq!(markdown_tree(&vault), before);
}

#[test]
fn configured_cancel_complete_and_merge_labels_match_capture() {
    let config_text = concat!(
        "relations:\n",
        "  cancel_labels:\n",
        "    - duplicate of\n",
        "  complete_labels:\n",
        "    - verified by\n",
        "  merge_labels:\n",
        "    - merged into\n",
    );
    for label in ["duplicate of", "verified by", "merged into"] {
        let temp = TempDir::new(&format!("bob-task-relate-{label}"));
        let (relate_vault, _) = setup(&temp, "relate-vault");
        let (capture_vault, day) = setup(&temp, "capture-vault");
        let relate_config = relate_vault.join("config.yml");
        let capture_config = capture_vault.join("config.yml");
        write_file(&relate_config, config_text);
        write_file(&capture_config, config_text);

        let output = run_relate(
            &temp,
            &relate_vault,
            &[
                "--offline",
                "-f",
                "json",
                "-l",
                label,
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
        let relate_json = parse_json(&output);
        let draft = format!(r#"@source+src1 ~target:tgt|"{label}""#);
        let capture =
            capture_live_config(&capture_vault, &day, &capture_config, &draft);
        for key in [
            "relation_updates",
            "relation_cancels",
            "relation_completes",
            "merges",
        ] {
            let captured_rows = capture_rows(&capture, key);
            assert_eq!(
                relate_json[key].as_array().unwrap().as_slice(),
                captured_rows.as_slice(),
                "{label} / {key}: {relate_json}\n{capture}"
            );
        }
        assert_eq!(markdown_tree(&relate_vault), markdown_tree(&capture_vault));
    }
}

#[test]
fn hidden_configured_label_keeps_its_effect_when_used() {
    let temp = TempDir::new("bob-task-relate-hidden-label");
    let (vault, _) = setup(&temp, "vault");
    let config = vault.join("config.yml");
    write_file(
        &config,
        "relations:\n  cancel_labels:\n    - duplicate of\n",
    );
    let mut hide = bob_command();
    hide.args([
        "relations",
        "hide",
        "-b",
        vault.to_str().expect("vault path is UTF-8"),
        "--allow-unused",
        "--",
        "duplicate of",
    ])
    .env("BOB_CONFIG_FILE", &config)
    .env(
        "BOB_VAULT_SYNC_LOCK_FILE",
        temp.path().join("bob_sync.lock"),
    );
    let hidden = hide.output().expect("hide relation label");
    assert_success(&hidden);

    let output = run_relate(
        &temp,
        &vault,
        &[
            "--offline",
            "-f",
            "json",
            "-l",
            "duplicate of",
            "-t",
            "target:tgt",
            "source:src1",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["relation_updates"][0]["label"], "duplicate of");
    assert_eq!(json["relation_updates"][0]["cancel_effect"], "cancelled");
    assert_eq!(json["relation_cancels"].as_array().unwrap().len(), 1);
    assert!(fs::read_to_string(vault.join("source.md"))
        .expect("read canceled source")
        .contains("- [-] #task Source one"),);
}

#[test]
fn unchanged_relation_readd_does_not_commit_or_create_recovery() {
    let temp = TempDir::new("bob-task-relate-unchanged");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source one ^src1\n  - 🪢 **LINKS:** [[target#^tgt]]\n- [ ] #task Source two ^src2\n",
    );
    let before = markdown_tree(&vault);
    let output = run_relate(
        &temp,
        &vault,
        &["--offline", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["relation_updates"][0]["action"], "unchanged");
    assert_eq!(json["applied"], serde_json::json!([]));
    assert!(json["commit"].is_null());
    assert!(json["recovery"].is_null());
    assert_eq!(markdown_tree(&vault), before);
}

#[test]
fn moving_cancel_reports_an_unavailable_target_without_moving_dependents() {
    let temp = TempDir::new("bob-task-relate-unavailable-target");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n",
    );
    write_file(
        &vault.join("source.md"),
        "- [ ] #task Source one [id:: src1] ^src1\n  - 🧱 **BLOCKS:** [[dependent#^dep]]\n",
    );
    write_file(
        &vault.join("target.md"),
        "- [x] #task Target [id:: tgt] ^tgt\n",
    );
    write_file(
        &vault.join("dependent.md"),
        "- [?] #task Waiting [dependsOn:: src1] [id:: dep] ^dep\n  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
    );

    let output = run_relate(
        &temp,
        &vault,
        &[
            "--offline",
            "-f",
            "json",
            "-l",
            "superseded by",
            "-t",
            "target:tgt",
            "source:src1",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let json = parse_json(&output);
    let dependents = &json["relation_cancels"][0]["dependents"];
    assert_eq!(dependents["target_verdict"], "closed");
    assert_eq!(dependents["moved"], serde_json::json!([]));
    assert_eq!(dependents["stayed"][0]["block_id"], "dep");
    assert_eq!(dependents["stayed"][0]["reason"], "target_unavailable");
    let dependent = fs::read_to_string(vault.join("dependent.md"))
        .expect("read dependent note");
    assert!(dependent.contains("DEPENDS ON:** [[source#^src1]]"));
}

#[test]
fn a_late_semantic_refusal_discards_the_whole_relation_batch() {
    let temp = TempDir::new("bob-task-relate-batch-refusal");
    let (vault, _) = setup(&temp, "vault");
    let before = markdown_tree(&vault);
    let output = run_relate(
        &temp,
        &vault,
        &[
            "--offline",
            "-f",
            "json",
            "-t",
            "target:tgt",
            "source:src1",
            "missing:task",
        ],
    );
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert!(json["error"]["code"].is_string(), "{json}");
    assert_eq!(json["relation_updates"], serde_json::json!([]));
    assert_eq!(markdown_tree(&vault), before);
}

#[test]
fn offline_commit_scopes_paths_and_keeps_unrelated_dirty_notes() {
    let temp = TempDir::new("bob-task-relate-scoped-commit");
    let (vault, _) = setup(&temp, "vault");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&vault)
            .output()
            .expect("run git in fixture");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Bob CLI Test"]);
    git(&["config", "user.email", "bob-cli-test@example.invalid"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    write_file(&vault.join("unrelated.md"), "unrelated edit\n");

    let output = run_relate(
        &temp,
        &vault,
        &["--offline", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["mode"], "offline");
    assert_eq!(
        json["commit"]["subject"],
        "bob task relate: “Source one” links to “Target”"
    );
    assert_eq!(
        json["commit"]["paths"],
        serde_json::json!(["source.md", "target.md"])
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(&["-c", "color.status=false", "status", "--short"]).stdout
        )
        .trim(),
        "?? unrelated.md"
    );
}
