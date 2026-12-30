//! CLI parity and transaction coverage for `bob task relate`.

use std::{
    collections::BTreeMap,
    fs,
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use fs2::FileExt;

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

fn init_local_git(vault: &Path) {
    git_in(vault, ["init", "-q"]);
    configure_test_git_identity(vault);
    git_in(vault, ["add", "."]);
    git_in(vault, ["commit", "-q", "-m", "task relate fixture"]);
}

fn relate_command(temp: &TempDir, vault: &Path, args: &[&str]) -> Command {
    task_command(temp, vault, "relate", args)
}

fn task_command(
    temp: &TempDir,
    vault: &Path,
    name: &str,
    args: &[&str],
) -> Command {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    let mut command = bob_command();
    command
        .args(["task", name])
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

fn reconcile_dry(vault: &Path, day: &Path) -> serde_json::Value {
    let output = bob_command()
        .args([
            "task",
            "reconcile",
            "--format",
            "json",
            "-r",
            "0",
            "--dry-run",
        ])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run reconcile dry-run");
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    serde_json::from_slice(&output.stdout).expect("reconcile JSON")
}

fn assert_reconcile_no_changes(result: &serde_json::Value) {
    for key in [
        "dependency_projection_updates",
        "adopted_dependency_lines",
        "healed_dependency_links",
        "canonicalized_dependency_lines",
        "blocks_line_updates",
    ] {
        assert_eq!(
            result[key].as_array().map(Vec::len),
            Some(0),
            "reconcile should not plan {key}: {result}"
        );
    }
    let dropped = result["dependency_warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|warning| warning["kind"] == "dependency_field_ids_dropped");
    assert!(
        !dropped,
        "reconcile should not warn dependency_field_ids_dropped: {result}"
    );
}

fn snapshot_all(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.expect("read entry").path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.is_file() {
                files.insert(path.clone(), fs::read(&path).expect("read file"));
            }
        }
    }
    if root.exists() {
        walk(root, &mut files);
    }
    files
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
    assert!(
        help.contains(r#"bob task relate -l "starts after""#),
        "help should show a copyable quoted label:\n{help}"
    );
    assert!(
        !help.contains(r#"\""starts after\""#),
        "help must not print literal backslash quotes:\n{help}"
    );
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

#[test]
fn cancel_label_on_project_settles_lifecycle_after_relation_commit() {
    let temp = TempDir::new("bob-task-relate-project-cancel");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("source.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n\n",
            "## Tasks\n\n",
            "- [ ] #task Project ^prj\n",
            "- [ ] #task Resident ^resident\n",
        ),
    );
    write_file(
        &vault.join("config.yml"),
        "relations:\n  cancel_labels:\n    - duplicate of\n",
    );
    init_local_git(&vault);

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
            "source:prj",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["relation_cancels"][0]["source"]["block_id"], "prj");
    assert_eq!(json["project_cascades"][0]["kind"], "cascade_canceled");
    assert_eq!(json["project_cascades"][0]["tasks"], 1);
    let source = fs::read_to_string(vault.join("source.md"))
        .expect("read project source");
    assert!(source.contains("status: canceled"), "{source}");
    assert!(
        source.contains(
            "- [-] #task Resident [closed_at:: 2026-11-02T10:20] \
             [cancelled:: 2026-11-02] ^resident\n"
        ),
        "the resident is canceled by lifecycle settle:\n{source}"
    );
}

#[test]
fn invalid_block_id_suffixes_refuse_without_writes() {
    let temp = TempDir::new("bob-task-relate-invalid-id");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  cancel_labels:\n    - duplicate of\n",
    );
    let before = snapshot_all(&vault);
    for locator in [
        "target:tgt|duplicate",
        "target:tgt||duplicate",
        "target:tgt!",
        "target:tgt=x",
        "[[target#^tgt|duplicate]]",
        "source:src1|other",
    ] {
        let args = if locator.contains("source") {
            vec!["--dry-run", "-f", "json", "-t", "target:tgt", locator]
        } else {
            vec!["--dry-run", "-f", "json", "-t", locator, "source:src1"]
        };
        let output = run_relate(&temp, &vault, &args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{locator}: {}",
            format_output(&output)
        );
        let json = parse_json(&output);
        assert_eq!(
            json["error"]["code"], "relate_invalid_block_id",
            "{locator}: {json}"
        );
        assert_eq!(json["relation_updates"], serde_json::json!([]));
        assert_eq!(snapshot_all(&vault), before, "{locator} mutated the vault");
    }
}

#[test]
fn dry_run_works_while_lock_is_held_and_writes_no_state_or_notes() {
    let temp = TempDir::new("bob-task-relate-dry-run-lock");
    let (vault, _) = setup(&temp, "vault");
    let before_vault = snapshot_all(&vault);
    let before_temp = snapshot_all(temp.path());
    let lock_path = temp.path().join("bob_sync.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
        .expect("open held lock file");
    lock.lock_exclusive().expect("hold maintenance lock");

    let output = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    FileExt::unlock(&lock).expect("release maintenance lock");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["relation_updates"].as_array().unwrap().len(), 1);
    assert!(json["pre_sync"].is_null());
    assert!(json["commit"].is_null());
    assert!(json["post_sync"].is_null());
    assert_eq!(json["applied"], serde_json::json!([]));
    assert_eq!(snapshot_all(&vault), before_vault);
    let mut after_temp = snapshot_all(temp.path());
    after_temp.remove(&lock_path);
    let mut expected_temp = before_temp;
    expected_temp.remove(&lock_path);
    assert_eq!(after_temp, expected_temp, "dry-run created extra files");
    assert_eq!(fs::metadata(&lock_path).expect("lock metadata").len(), 0);
}

#[test]
fn live_zero_budget_refuses_a_held_lock_before_writing() {
    let temp = TempDir::new("bob-task-relate-held-lock");
    let (vault, _) = setup(&temp, "vault");
    let before = snapshot_all(&vault);
    let lock_path = temp.path().join("bob_sync.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
        .expect("open held lock file");
    lock.lock_exclusive().expect("hold maintenance lock");
    let output = run_relate(
        &temp,
        &vault,
        &["-r", "0", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    FileExt::unlock(&lock).expect("release maintenance lock");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "lock");
    assert_eq!(json["error"]["code"], "maintenance_lock");
    assert_eq!(snapshot_all(&vault), before);
}

#[test]
fn pre_sync_failure_does_not_write_relate_data() {
    let temp = TempDir::new("bob-task-relate-pre-sync-failure");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source one ^src1\n",
    );
    write_file(
        &vault.join("target.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target ^tgt\n",
    );
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("day.md"), "## Pomodoros\n");
    git_in(&vault, ["add", "source.md", "target.md", "day.md"]);
    git_in(&vault, ["commit", "-q", "-m", "pre-sync fixture"]);
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let target_before = fs::read(vault.join("target.md")).expect("read target");
    let invalid_state_path = temp.path().join("state-is-a-directory");
    fs::create_dir_all(&invalid_state_path)
        .expect("create invalid state destination");

    let output = relate_command(
        &temp,
        &vault,
        &["-f", "json", "-t", "target:tgt", "source:src1"],
    )
    .env("BOB_VAULT_SYNC_STATE_FILE", &invalid_state_path)
    .output()
    .expect("run pre-sync failure case");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "pre_sync");
    assert_eq!(json["pre_sync"]["ok"], false);
    assert!(json["commit"].is_null());
    assert!(json["post_sync"].is_null());
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert_eq!(
        fs::read(vault.join("target.md")).expect("read target after"),
        target_before
    );
    assert!(!fs::read_to_string(vault.join("source.md"))
        .unwrap()
        .contains("[[target#^tgt]]"));
}

fn moving_fixture(
    temp: &TempDir,
    name: &str,
    config: &str,
) -> (PathBuf, PathBuf) {
    let vault = temp.path().join(name);
    write_file(&vault.join("config.yml"), config);
    write_file(
        &vault.join("source.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Source one ^src1\n",
            "  - 🧱 **BLOCKS:** [[dependent#^dep]]\n",
        ),
    );
    write_file(
        &vault.join("target.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target ^tgt\n",
    );
    write_file(
        &vault.join("dependent.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [?] #task Waiting [dependsOn:: source__src1] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
        ),
    );
    write_blocked_tasks_settings(&vault);
    let day = vault.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] Unrelated placeholder\n");
    (vault, day)
}

#[test]
fn moving_cancel_and_complete_match_capture_and_reconcile_is_noop() {
    let cancel_config =
        "relations:\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n";
    let complete_config =
        "relations:\n  complete_labels:\n    - {label: implemented by, dependents: move}\n";
    for (label, config, draft) in [
        (
            "superseded by",
            cancel_config,
            r#"@source+src1 ~target:tgt|"superseded by""#,
        ),
        (
            "implemented by",
            complete_config,
            r#"@source+src1 ~target:tgt|"implemented by""#,
        ),
    ] {
        let temp = TempDir::new(&format!("bob-task-relate-moving-{label}"));
        let (relate_vault, relate_day) =
            moving_fixture(&temp, "relate-vault", config);
        let (capture_vault, capture_day) =
            moving_fixture(&temp, "capture-vault", config);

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
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: {}",
            format_output(&output)
        );
        let relate_json = parse_json(&output);
        let capture = capture_live_config(
            &capture_vault,
            &capture_day,
            &capture_vault.join("config.yml"),
            draft,
        );
        for key in [
            "relation_updates",
            "relation_cancels",
            "relation_completes",
            "merges",
        ] {
            assert_eq!(
                relate_json[key].as_array().unwrap().as_slice(),
                capture_rows(&capture, key).as_slice(),
                "{label} / {key}: {relate_json}\n{capture}"
            );
        }
        assert_eq!(relate_json["pull_in"], capture["pull_in"]);
        assert_eq!(
            markdown_tree(&relate_vault),
            markdown_tree(&capture_vault),
            "{label} markdown trees diverged"
        );
        let dependents = if label == "superseded by" {
            &relate_json["relation_cancels"][0]["dependents"]
        } else {
            &relate_json["relation_completes"][0]["dependents"]
        };
        assert!(
            dependents["moved"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["block_id"] == "dep"),
            "{label} should move dep: {dependents}"
        );
        assert!(
            dependents["stayed"].as_array().unwrap().is_empty(),
            "{label} should move every dependent: {dependents}"
        );
        let offer_rows = relate_json["pull_in"]["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("rows")?.as_array())
            .flatten();
        assert!(
            offer_rows.clone().all(|row| row["block_id"] != "dep"),
            "{label} moved dep must not be offered: {}",
            relate_json["pull_in"]
        );

        let after = markdown_tree(&relate_vault);
        let repeat = run_relate(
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
        assert_eq!(
            repeat.status.code(),
            Some(0),
            "{label} repeat: {}",
            format_output(&repeat)
        );
        let repeat_json = parse_json(&repeat);
        assert_eq!(repeat_json["applied"], serde_json::json!([]));
        assert!(repeat_json["commit"].is_null());
        assert_eq!(markdown_tree(&relate_vault), after);

        let reconcile = bob_command()
            .args(["task", "reconcile", "--dry-run", "-f", "human", "-r", "0"])
            .arg("--bob-dir")
            .arg(&relate_vault)
            .env("BOB_DAY_FILE", &relate_day)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", relate_vault.join("config.yml"))
            .env("HOME", temp.path().join("home"))
            .env("XDG_STATE_HOME", temp.path().join("reconcile-state"))
            .env("NO_COLOR", "1")
            .output()
            .expect("reconcile dry-run");
        assert_success(&reconcile);
        let human = stdout(&reconcile);
        assert!(
            human.contains("already in sync, no changes"),
            "{label} reconcile should be a no-op:\n{}",
            format_output(&reconcile)
        );
        assert_eq!(markdown_tree(&relate_vault), after);
        let _ = offer_rows;
    }
}

#[test]
fn moving_complete_pull_in_none_and_all_match_capture() {
    let config = "relations:\n  complete_labels:\n    - implemented by\n";
    for picks in ["none", "all"] {
        let temp = TempDir::new(&format!("bob-task-relate-pull-{picks}"));
        let (relate_vault, _) = setup(&temp, "relate-vault");
        let (capture_vault, capture_day) = setup(&temp, "capture-vault");
        write_file(&relate_vault.join("config.yml"), config);
        write_file(&capture_vault.join("config.yml"), config);
        write_file(
            &relate_vault.join("source.md"),
            concat!(
                "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
                "- [ ] #task Source one [id:: src1] ^src1\n",
                "- [?] #task Waiting [dependsOn:: src1] [id:: dep] ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
            ),
        );
        write_file(
            &capture_vault.join("source.md"),
            concat!(
                "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
                "- [ ] #task Source one [id:: src1] ^src1\n",
                "- [?] #task Waiting [dependsOn:: src1] [id:: dep] ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
            ),
        );
        let output = run_relate(
            &temp,
            &relate_vault,
            &[
                "--offline",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-p",
                picks,
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{picks}: {}",
            format_output(&output)
        );
        let relate_json = parse_json(&output);
        let capture = capture_live_config(
            &capture_vault,
            &capture_day,
            &capture_vault.join("config.yml"),
            r#"@source+src1 ~target:tgt|"implemented by""#,
        );
        // Capture live does not take --pull-in; compare relate against a
        // dry-run capture that does.
        let capture_picks = bob_command()
            .args(["capture", "-d", "-f", "json", "-b"])
            .arg(&capture_vault)
            .args(["-p", picks, "--"])
            .arg(r#"@source+src1 ~target:tgt|"implemented by""#)
            .env("BOB_DAY_FILE", &capture_day)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", capture_vault.join("config.yml"))
            .output()
            .expect("capture with pull-in");
        assert_success(&capture_picks);
        let capture_json: serde_json::Value =
            serde_json::from_slice(&capture_picks.stdout)
                .expect("capture json");
        assert_eq!(
            relate_json["pull_in"]["choice"], capture_json["pull_in"]["choice"],
            "{picks}: {relate_json}\n{capture_json}"
        );
        let _ = capture;
    }
}

#[test]
fn human_report_distinguishes_preview_success_unchanged_and_refusal() {
    let temp = TempDir::new("bob-task-relate-human");
    let (vault, _) = setup(&temp, "vault");

    let dry = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&dry);
    let dry_out = stdout(&dry);
    assert!(
        dry_out.contains("Would relate"),
        "dry-run should preview:\n{}",
        format_output(&dry)
    );
    assert!(
        !dry_out.contains("Related"),
        "dry-run must not claim a live write:\n{dry_out}"
    );

    let live = run_relate(
        &temp,
        &vault,
        &["--offline", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&live);
    assert!(
        stdout(&live).contains("Related"),
        "live apply should report success:\n{}",
        format_output(&live)
    );

    let again = run_relate(
        &temp,
        &vault,
        &["--offline", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&again);
    let again_out = stdout(&again);
    assert!(
        again_out.contains("Unchanged"),
        "re-add should report unchanged:\n{}",
        format_output(&again)
    );
    assert!(
        !again_out.contains("Related"),
        "unchanged must not reuse the success verb:\n{again_out}"
    );

    let refused = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-t", "target:tgt|x", "source:src1"],
    );
    assert_eq!(
        refused.status.code(),
        Some(1),
        "{}",
        format_output(&refused)
    );
    let refused_out = stdout(&refused);
    assert!(
        !refused_out.contains("Would relate")
            && !refused_out.contains("Related"),
        "a refused plan must not print a success verb:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("plan:"),
        "refusal should keep the stage on stderr:\n{}",
        format_output(&refused)
    );
}

fn assert_write_images(json: &serde_json::Value) {
    let planned = json["planned_paths"].as_array().expect("planned_paths");
    let images = json["write_images"].as_array().expect("write_images");
    assert_eq!(
        images.len(),
        planned.len(),
        "write_images must cover planned_paths: {json}"
    );
    for image in images {
        let path = image["path"].as_str().expect("write image path");
        assert!(
            planned.iter().any(|value| value == path),
            "write image {path} missing from planned_paths: {json}"
        );
        for key in ["before_sha256", "after_sha256"] {
            if image[key].is_null() {
                continue;
            }
            let digest = image[key].as_str().unwrap_or("");
            assert_eq!(digest.len(), 64, "{key} {image}");
            assert!(
                digest.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f')),
                "{key} must be lowercase hex: {image}"
            );
        }
    }
}

#[test]
fn dry_run_and_no_op_emit_planned_write_scope() {
    let temp = TempDir::new("bob-task-relate-write-scope-dry");
    let (vault, _) = setup(&temp, "vault");
    let dry = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&dry);
    let dry_json = parse_json(&dry);
    assert_eq!(dry_json["applied"], serde_json::json!([]));
    assert!(
        dry_json["planned_paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "source.md"),
        "{dry_json}"
    );
    assert_write_images(&dry_json);

    let live = run_relate(
        &temp,
        &vault,
        &["--offline", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&live);
    let live_json = parse_json(&live);
    assert_write_images(&live_json);
    let applied = live_json["applied"].as_array().expect("applied");
    let planned = live_json["planned_paths"].as_array().expect("planned");
    for path in applied {
        assert!(
            planned.contains(path),
            "applied {path} missing from planned_paths: {live_json}"
        );
    }

    let noop = run_relate(
        &temp,
        &vault,
        &["--offline", "-f", "json", "-t", "target:tgt", "source:src1"],
    );
    assert_success(&noop);
    let noop_json = parse_json(&noop);
    assert_eq!(noop_json["planned_paths"], serde_json::json!([]));
    assert_eq!(noop_json["write_images"], serde_json::json!([]));
    assert_eq!(noop_json["applied"], serde_json::json!([]));
}

#[test]
fn plan_failure_emits_empty_write_scope() {
    let temp = TempDir::new("bob-task-relate-write-scope-fail");
    let (vault, _) = setup(&temp, "vault");
    let output = run_relate(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "-t", "target", "source:src1"],
    );
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["planned_paths"], serde_json::json!([]));
    assert_eq!(json["write_images"], serde_json::json!([]));
}

#[test]
fn moving_cancel_planned_paths_include_cross_note_dependents() {
    let temp = TempDir::new("bob-task-relate-write-scope-move");
    let (vault, _) = moving_fixture(
        &temp,
        "vault",
        "relations:\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n",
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
    assert_success(&output);
    let json = parse_json(&output);
    assert_write_images(&json);
    let planned = json["planned_paths"].as_array().expect("planned_paths");
    for path in ["source.md", "target.md", "dependent.md"] {
        assert!(
            planned.iter().any(|value| value == path),
            "moving cancel should plan {path}: {json}"
        );
    }
    let applied = json["applied"].as_array().expect("applied");
    for path in applied {
        assert!(
            planned.contains(path),
            "applied {path} missing from planned_paths: {json}"
        );
    }
}

#[test]
fn selected_offer_paths_keep_write_images() {
    let temp = TempDir::new("bob-task-relate-write-scope-offers");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  complete_labels:\n    - implemented by\n",
    );
    write_file(
        &vault.join("source.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Source one [id:: src1] ^src1\n",
            "- [?] #task Waiting [dependsOn:: src1] [id:: dep] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
        ),
    );
    for picks in ["none", "all"] {
        let output = run_relate(
            &temp,
            &vault,
            &[
                "--dry-run",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-p",
                picks,
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{picks}: {}",
            format_output(&output)
        );
        let json = parse_json(&output);
        assert_write_images(&json);
        assert!(
            !json["planned_paths"].as_array().unwrap().is_empty(),
            "{picks}: {json}"
        );
    }
}

#[test]
fn moving_relate_onto_bare_id_target_is_reconcile_noop() {
    let temp = TempDir::new("bob-task-relate-bare-id");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n",
    );
    write_file(
        &vault.join("source.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Source one [id:: src1] ^src1\n",
            "  - 🧱 **BLOCKS:** [[dependent#^dep]]\n",
        ),
    );
    write_file(
        &vault.join("target.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target [id:: tgt] ^tgt\n",
    );
    write_file(
        &vault.join("dependent.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [?] #task Waiting [dependsOn:: src1] [id:: dep] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[source#^src1]]\n",
        ),
    );
    write_blocked_tasks_settings(&vault);
    let day = vault.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] Unrelated placeholder\n");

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
    let dependent =
        fs::read_to_string(vault.join("dependent.md")).expect("read dependent");
    assert!(
        dependent.contains("[dependsOn:: tgt]"),
        "D keeps T's existing id:\n{dependent}"
    );
    assert!(
        !dependent.contains("target__tgt"),
        "D must not synthesize T's canonical id:\n{dependent}"
    );
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));
}

#[test]
fn close_after_explains_a_relabel_once_and_only_in_the_new_direction() {
    let temp = TempDir::new("bob-task-relate-close-after");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations: {close_after_labels: [finished with]}\n",
    );
    write_file(
        &vault.join("source.md"),
        "- [ ] #task Source one ^src1\n  - 🪢 **LINKS:** [[target#^tgt]]\n- [ ] #task Source two ^src2\n  - 🪢 **LINKS:** finished with [[target#^tgt]]\n",
    );
    let args = [
        "-d",
        "-l",
        "finished with",
        "-t",
        "target:tgt",
        "source:src1",
        "source:src2",
    ];
    let before = markdown_tree(&vault);
    let expected = "✓ Completes “Source one” when “Target” is done";
    let output = run_relate(&temp, &vault, &args);
    assert_success(&output);
    assert_eq!(stdout(&output).matches(expected).count(), 1);
    let output =
        run_relate(&temp, &vault, &[&args[..], &["-f", "json"]].concat());
    assert_success(&output);
    let report = parse_json(&output);
    let updates = &report["relation_updates"];
    assert_eq!(updates[0]["action"], "relabeled", "{report}");
    assert_eq!(updates[0]["close_after_message"], expected);
    assert_eq!(updates[1]["action"], "unchanged");
    assert!(updates[1].get("close_after_message").is_none());
    assert_eq!(markdown_tree(&vault), before);
}

fn close_after(
    temp: &TempDir,
    vault: &Path,
    args: &[&str],
) -> serde_json::Value {
    let output = task_command(temp, vault, "close-after", args)
        .env("BOB_DAY_FILE", vault.join("day.md"))
        .output()
        .expect("run close-after");
    assert_success(&output);
    parse_json(&output)
}

const WAIT: &str = "- [ ] #task Report ^report\n  - 🪢 **LINKS:** closed after [[source#^src1]]\n";

#[test]
fn close_after_is_guarded_scoped_and_idempotent() {
    let temp = TempDir::new("bob-task-close-after");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  close_after_labels: [closed after]\n",
    );
    write_file(&vault.join("source.md"), "- [x] #task Build [closed_at:: 2026-11-02T08:45] [completion:: 2026-11-02] ^src1\n");
    write_file(&vault.join("report.md"), &WAIT.replace('\n', "\r\n"));
    write_file(&vault.join("more.md"), concat!(
        "- [ ] #task Read\r\n  - 🪢 **LINKS:** closed after [[report#^report]]\r\n",
        "- [ ] #task Later ^later\r\n  - 🪢 **LINKS:** closed after [[source#^src1]] • closed after [[target#^tgt]]\r\n",
    ));
    init_local_git(&vault);
    let before = markdown_tree(&vault);
    let dry =
        close_after(&temp, &vault, &["-d", "-f", "json", "[[source#^src1]]"]);
    assert_eq!(markdown_tree(&vault), before);
    assert_eq!(dry["schema_version"], 1);
    assert_eq!(dry["tasks"][0]["title"], "Build");
    assert_eq!(
        dry["accept_message"],
        "Accepting also closes “Report” and “Read”"
    );
    assert_eq!(dry["waiting"][0]["title"], "Later");
    assert_eq!(dry["closed"][1]["block_id"], serde_json::Value::Null);
    assert_eq!(dry["closed"][0]["before"], "- [ ] #task Report ^report");
    assert_eq!(dry["closed"][0]["line"], 1);
    assert!(dry["closed"][0]["after"]
        .as_str()
        .unwrap()
        .contains("2026-11-02T08:45"));
    assert_eq!(dry["applied"], serde_json::json!([]));
    assert_eq!(dry["write_images"].as_array().unwrap().len(), 2);
    let args = &["-o", "-f", "json", "source:src1"];
    let live = close_after(&temp, &vault, args);
    assert!(live.get("accept_message").is_none());
    for key in [
        "tasks",
        "closed",
        "held",
        "waiting",
        "message",
        "planned_paths",
        "write_images",
    ] {
        assert_eq!(live[key], dry[key], "{key}");
    }
    assert_eq!(live["applied"].as_array().unwrap().len(), 2);
    assert!(live["commit"]["sha"].is_string());
    assert_eq!(live["commit"]["paths"].as_array().unwrap().len(), 2);
    assert!(fs::read_to_string(vault.join("more.md"))
        .unwrap()
        .contains("]\r\n  - 🪢"));
    let again = close_after(&temp, &vault, args);
    assert_eq!(again["planned_paths"], serde_json::json!([]));
    assert_eq!(again["applied"], serde_json::json!([]));
    assert_eq!(again["message"], "");
    assert!(again["commit"].is_null());
}

#[test]
fn close_after_previews_open_targets_without_staging_them_and_reports_cancels()
{
    let temp = TempDir::new("bob-task-close-after-preview");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  close_after_labels: [closed after]\n",
    );
    write_file(
        &vault.join("source.md"),
        &format!("- [ ] #task Build ^src1\n{WAIT}"),
    );
    let before = markdown_tree(&vault);
    let dry = close_after(&temp, &vault, &["-d", "-f", "json", "source:src1"]);
    assert_eq!(dry["message"], "✓ Build · also closed “Report”");
    assert_eq!(dry["accept_message"], "Accepting also closes “Report”");
    assert_eq!(dry["closed"][0]["line"], 2);
    let refusal = task_command(
        &temp,
        &vault,
        "close-after",
        &["-o", "-f", "json", "source:src1"],
    )
    .output()
    .unwrap();
    assert_eq!(refusal.status.code(), Some(1));
    assert_eq!(parse_json(&refusal)["error"]["code"], "task_not_done");
    assert_eq!(markdown_tree(&vault), before);

    let canceled = format!("- [-] #task Build ^src1\n{WAIT}");
    write_file(&vault.join("source.md"), &canceled);
    let dry = close_after(&temp, &vault, &["-d", "-f", "json", "source:src1"]);
    assert!(dry.get("accept_message").is_none());
    let live = close_after(&temp, &vault, &["-o", "-f", "json", "source:src1"]);
    assert_eq!(live["held"][0]["reason"], "canceled");
    assert_eq!(
        live["message"],
        "“Report” was waiting for this · still open"
    );
    assert_eq!(
        fs::read_to_string(vault.join("source.md")).unwrap(),
        canceled
    );
}

#[test]
fn relate_close_after_follows_a_move_and_releases_on_free() {
    for (policy, done) in [("move", false), ("move", true), ("free", false)] {
        let temp = TempDir::new("bob-task-relate-close-after");
        let (vault, day) = setup(&temp, "vault");
        let config = vault.join("config.yml");
        write_file(&config, &format!("relations:\n  close_after_labels: [closed after]\n  complete_labels:\n    - {{label: implemented by, dependents: {policy}}}\n"));
        write_file(&vault.join("report.md"), WAIT);
        if done {
            write_file(&vault.join("target.md"), "- [x] #task Target ^tgt\n");
        }
        let output = run_relate(
            &temp,
            &vault,
            &[
                "-o",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&output);
        let mut doc = parse_json(&output);
        if policy == "move" && !done {
            assert!(doc.get("close_after").is_none(), "{doc}");
            assert_eq!(
                fs::read_to_string(vault.join("report.md")).unwrap(),
                WAIT
            );
            doc = capture_live_config(&vault, &day, &config, "!target:tgt");
        }
        assert_eq!(doc["close_after"]["closed"][0]["title"], "Report", "{doc}");
        assert!(fs::read_to_string(vault.join("report.md"))
            .unwrap()
            .starts_with("- [x]"));
    }
}

#[test]
fn close_after_validates_the_whole_request_and_obeys_the_maintenance_lock() {
    let temp = TempDir::new("bob-task-close-after-many");
    let (vault, _) = setup(&temp, "vault");
    write_file(
        &vault.join("config.yml"),
        "relations:\n  close_after_labels: [closed after]\n",
    );
    write_file(&vault.join("source.md"), "- [x] #task Build ^src1\n");
    write_file(&vault.join("report.md"), WAIT);
    let before = markdown_tree(&vault);
    let args = &["-o", "-f", "json", "-r", "0", "source:src1", "target:tgt"];
    let refused = task_command(&temp, &vault, "close-after", args)
        .output()
        .unwrap();
    assert_eq!(parse_json(&refused)["error"]["code"], "task_not_done");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(temp.path().join("bob_sync.lock"))
        .unwrap();
    lock.lock_exclusive().unwrap();
    let locked = task_command(&temp, &vault, "close-after", args)
        .output()
        .unwrap();
    assert_eq!(parse_json(&locked)["error"]["code"], "maintenance_lock");
    let dry = close_after(
        &temp,
        &vault,
        &[
            "-d",
            "-f",
            "json",
            "source:src1",
            "target:tgt",
            "[[source#^src1]]",
        ],
    );
    FileExt::unlock(&lock).unwrap();
    assert_eq!(dry["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(dry["closed"].as_array().unwrap().len(), 1);
    assert_eq!(markdown_tree(&vault), before);
}

#[test]
fn relate_reports_agent_starts_matching_capture_for_one_and_two_agents() {
    let config_text = concat!(
        "relations:\n",
        "  agent_wait_labels: [starts after]\n",
        "  complete_labels: [implemented by]\n",
    );
    for (count, suffix, extra) in [
        (1, " · starts 1 agent", ""),
        (
            2,
            " · starts 2 agents",
            "- [ ] #task Wait two #agent ^w2\n  - 🪢 **LINKS:** starts after [[source#^src1]]\n",
        ),
    ] {
        let temp = TempDir::new(&format!("bob-task-relate-starts-{count}"));
        let (relate_vault, _) = setup(&temp, "relate-vault");
        let (capture_vault, day) = setup(&temp, "capture-vault");
        let source = format!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n\
             - [/] #task Source one ^src1\n\
             - [ ] #task Wait one #agent ^w1\n  - 🪢 **LINKS:** starts after [[source#^src1]]\n\
             {extra}"
        );
        for vault in [&relate_vault, &capture_vault] {
            write_file(&vault.join("config.yml"), config_text);
            write_file(&vault.join("source.md"), &source);
        }

        let preview_human = run_relate(
            &temp,
            &relate_vault,
            &["-d", "-l", "implemented by", "-t", "target:tgt", "source:src1"],
        );
        assert_success(&preview_human);
        let preview_text = stdout(&preview_human);
        assert!(
            preview_text.lines().any(|line| {
                line.contains("✓ would complete “Source one”")
                    && line.ends_with(suffix)
            }),
            "{preview_text}"
        );
        assert!(!preview_text.contains("⧗ starts"), "{preview_text}");

        let preview_json = run_relate(
            &temp,
            &relate_vault,
            &[
                "-d",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&preview_json);
        let dry_doc = parse_json(&preview_json);

        let live_human = run_relate(
            &temp,
            &relate_vault,
            &["-o", "-l", "implemented by", "-t", "target:tgt", "source:src1"],
        );
        assert_success(&live_human);
        let live_text = stdout(&live_human);
        assert!(
            live_text.lines().any(|line| {
                line.contains("✓ completed “Source one”")
                    && line.ends_with(suffix)
            }),
            "{live_text}"
        );
        assert!(!live_text.contains("⧗ starts"), "{live_text}");

        // Fresh vault for live JSON so we verify preview == live == capture.
        let (live_vault, _) = setup(&temp, "live-vault");
        write_file(&live_vault.join("config.yml"), config_text);
        write_file(&live_vault.join("source.md"), &source);
        let live_json = run_relate(
            &temp,
            &live_vault,
            &[
                "-o",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&live_json);
        let live_doc = parse_json(&live_json);

        let capture_doc = capture_live_config(
            &capture_vault,
            &day,
            &capture_vault.join("config.yml"),
            "@source+src1 ~target:tgt|\"implemented by\"",
        );
        assert_eq!(dry_doc["agent_starts"], live_doc["agent_starts"]);
        assert_eq!(live_doc["agent_starts"], capture_doc["agent_starts"]);
        assert_eq!(
            live_doc["agent_starts"].as_array().map(Vec::len),
            Some(count),
            "{live_doc}"
        );
        assert_eq!(
            live_doc["agent_starts"][0]["after"],
            serde_json::json!([{
                "note_path": "source.md",
                "block_id": "src1",
                "text": "Source one",
            }])
        );
        assert_eq!(markdown_tree(&live_vault), markdown_tree(&capture_vault));
    }
}

#[test]
fn relate_omits_agent_starts_when_held_canceled_or_unconfigured() {
    let cases = [
        (
            "held",
            "relations:\n  agent_wait_labels: [starts after]\n  complete_labels: [implemented by]\n",
            "implemented by",
            "- [ ] #task Wait one #agent ^w1\n  - 🪢 **LINKS:** starts after [[source#^src1]] • starts after [[target#^tgt]]\n",
            "- [ ] #task Target ^tgt\n",
        ),
        (
            "cancel-free",
            "relations:\n  agent_wait_labels: [starts after]\n  cancel_labels: [duplicate of]\n",
            "duplicate of",
            "- [ ] #task Wait one #agent ^w1\n  - 🪢 **LINKS:** starts after [[source#^src1]]\n",
            "- [x] #task Target ^tgt\n",
        ),
        (
            "cancel-move",
            "relations:\n  agent_wait_labels: [starts after]\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n",
            "superseded by",
            "- [ ] #task Wait one #agent ^w1\n  - 🪢 **LINKS:** starts after [[source#^src1]]\n",
            "- [x] #task Target ^tgt\n",
        ),
        (
            "no-wait-labels",
            "relations:\n  complete_labels: [implemented by]\n",
            "implemented by",
            "- [ ] #task Wait one #agent ^w1\n  - 🪢 **LINKS:** starts after [[source#^src1]]\n",
            "- [ ] #task Target ^tgt\n",
        ),
    ];
    for (name, config_text, label, waiter, target_task) in cases {
        let temp = TempDir::new(&format!("bob-task-relate-no-starts-{name}"));
        let (relate_vault, _) = setup(&temp, "relate-vault");
        let (capture_vault, day) = setup(&temp, "capture-vault");
        let source = format!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [/] #task Source one ^src1\n{waiter}"
        );
        let target =
            format!("---\ntype: [[area]]\n---\n\n## Tasks\n\n{target_task}");
        for vault in [&relate_vault, &capture_vault] {
            write_file(&vault.join("config.yml"), config_text);
            write_file(&vault.join("source.md"), &source);
            write_file(&vault.join("target.md"), &target);
        }

        let preview_human = run_relate(
            &temp,
            &relate_vault,
            &["-d", "-l", label, "-t", "target:tgt", "source:src1"],
        );
        assert_success(&preview_human);
        assert!(
            !stdout(&preview_human).contains("starts "),
            "{name}: {}",
            stdout(&preview_human)
        );

        let preview_json = run_relate(
            &temp,
            &relate_vault,
            &[
                "-d",
                "-f",
                "json",
                "-l",
                label,
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&preview_json);
        let dry_doc = parse_json(&preview_json);
        assert!(dry_doc.get("agent_starts").is_none(), "{name}: {dry_doc}");

        let live_json = run_relate(
            &temp,
            &relate_vault,
            &[
                "-o",
                "-f",
                "json",
                "-l",
                label,
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&live_json);
        let live_doc = parse_json(&live_json);
        assert!(live_doc.get("agent_starts").is_none(), "{name}: {live_doc}");

        let capture_doc = capture_live_config(
            &capture_vault,
            &day,
            &capture_vault.join("config.yml"),
            &format!("@source+src1 ~target:tgt|\"{label}\""),
        );
        assert!(
            capture_doc.get("agent_starts").is_none(),
            "{name}: {capture_doc}"
        );
    }
}

#[test]
fn relate_moving_complete_label_reports_start_only_when_replacement_is_finished(
) {
    let config_text = concat!(
        "relations:\n",
        "  agent_wait_labels: [starts after]\n",
        "  complete_labels:\n",
        "    - {label: implemented by, dependents: move}\n",
    );
    let source = concat!(
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
        "- [/] #task Source one ^src1\n",
        "- [ ] #task Wait one #agent ^w1\n",
        "  - 🪢 **LINKS:** starts after [[source#^src1]]\n",
    );
    for (name, target_line, expects_start) in [
        ("finished", "- [x] #task Target ^tgt\n", true),
        ("unfinished", "- [ ] #task Target ^tgt\n", false),
    ] {
        let temp = TempDir::new(&format!("bob-task-relate-move-starts-{name}"));
        let (relate_vault, _) = setup(&temp, "relate-vault");
        let (capture_vault, day) = setup(&temp, "capture-vault");
        let target =
            format!("---\ntype: [[area]]\n---\n\n## Tasks\n\n{target_line}");
        for vault in [&relate_vault, &capture_vault] {
            write_file(&vault.join("config.yml"), config_text);
            write_file(&vault.join("source.md"), source);
            write_file(&vault.join("target.md"), &target);
        }

        let preview_human = run_relate(
            &temp,
            &relate_vault,
            &[
                "-d",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&preview_human);
        let preview_text = stdout(&preview_human);

        let preview_json = run_relate(
            &temp,
            &relate_vault,
            &[
                "-d",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&preview_json);
        let dry_doc = parse_json(&preview_json);

        let live_json = run_relate(
            &temp,
            &relate_vault,
            &[
                "-o",
                "-f",
                "json",
                "-l",
                "implemented by",
                "-t",
                "target:tgt",
                "source:src1",
            ],
        );
        assert_success(&live_json);
        let live_doc = parse_json(&live_json);

        let capture_doc = capture_live_config(
            &capture_vault,
            &day,
            &capture_vault.join("config.yml"),
            "@source+src1 ~target:tgt|\"implemented by\"",
        );
        assert_eq!(dry_doc.get("agent_starts"), live_doc.get("agent_starts"));
        assert_eq!(
            live_doc.get("agent_starts"),
            capture_doc.get("agent_starts")
        );
        if expects_start {
            assert!(
                preview_text.lines().any(|line| {
                    line.contains("✓ would complete “Source one”")
                        && line.ends_with(" · starts 1 agent")
                }),
                "{name}: {preview_text}"
            );
            assert_eq!(
                live_doc["agent_starts"],
                serde_json::json!([{
                    "note_path": "source.md",
                    "block_id": "w1",
                    "line": 8,
                    "text": "Wait one",
                    "after": [{
                        "note_path": "source.md",
                        "block_id": "src1",
                        "text": "Source one",
                    }],
                }]),
                "{name}: {live_doc}"
            );
        } else {
            assert!(
                !preview_text.contains("starts "),
                "{name}: {preview_text}"
            );
            assert!(
                live_doc.get("agent_starts").is_none(),
                "{name}: {live_doc}"
            );
        }
    }
}

#[test]
fn relate_prints_separate_line_for_unnamed_agent_starts() {
    let temp = TempDir::new("bob-task-relate-unnamed-starts");
    let (relate_vault, _) = setup(&temp, "relate-vault");
    let (capture_vault, day) = setup(&temp, "capture-vault");
    let config_text = concat!(
        "relations:\n",
        "  agent_wait_labels: [starts after]\n",
        "  complete_labels: [implemented by]\n",
    );
    let source = concat!(
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
        "- [/] #task Source one ^src1\n",
        "  - ![[source#^sub]]\n",
        "- [/] #task Subtask ^sub\n",
        "- [ ] #task Wait one #agent ^w1\n",
        "  - 🪢 **LINKS:** starts after [[source#^sub]]\n",
    );
    for vault in [&relate_vault, &capture_vault] {
        write_file(&vault.join("config.yml"), config_text);
        write_file(&vault.join("source.md"), source);
    }

    let preview_human = run_relate(
        &temp,
        &relate_vault,
        &[
            "-d",
            "-l",
            "implemented by",
            "-t",
            "target:tgt",
            "source:src1",
        ],
    );
    assert_success(&preview_human);
    let text = stdout(&preview_human);
    assert!(
        text.lines().any(|line| line == "  ⧗ starts 1 agent"),
        "{text}"
    );
    assert!(!text.contains(" · starts 1 agent"), "{text}");

    let live_json = run_relate(
        &temp,
        &relate_vault,
        &[
            "-o",
            "-f",
            "json",
            "-l",
            "implemented by",
            "-t",
            "target:tgt",
            "source:src1",
        ],
    );
    assert_success(&live_json);
    let live_doc = parse_json(&live_json);
    let capture_doc = capture_live_config(
        &capture_vault,
        &day,
        &capture_vault.join("config.yml"),
        "@source+src1 ~target:tgt|\"implemented by\"",
    );
    assert_eq!(live_doc["agent_starts"], capture_doc["agent_starts"]);
    assert_eq!(
        live_doc["agent_starts"][0]["after"],
        serde_json::json!([{
            "note_path": "source.md",
            "block_id": "sub",
            "text": "Subtask",
        }])
    );
}
