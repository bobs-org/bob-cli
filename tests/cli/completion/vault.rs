//! Vault-aware value kinds: partial-parse context, read-only
//! providers behind the 150 ms deadline, and the read-only
//! enforcement test.
//!
//! Every case runs the built binary against a small fixture vault,
//! so the goldens cover context parsing, the providers, and the
//! presenter together. `BOB_NOW` pins the daily note the Pomodoro
//! provider reads.

use crate::support::*;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Instant;

const BOB_NOW: &str = "2026-06-01 09:10:01";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    repo: PathBuf,
    config: PathBuf,
}

/// A vault with one area (`cash`), one project (`dev`), open tasks
/// with block IDs, drawers, and a daily note with open
/// Pomodoros; plus a plugins repo checkout and a priority config.
fn fixture() -> Fixture {
    let temp = TempDir::new("bob-cli-complete-vault");
    let vault = temp.path().join("vault");
    write_capture_task_settings(&vault);
    write_file(
        &vault.join("cash.md"),
        concat!(
            "---\n",
            "type: \"[[area]]\"\n",
            "---\n",
            "# Cash\n",
            "\n",
            "## Shopping\n",
            "\n",
            "## Ideas\n",
            "\n",
            "- [ ] #task Buy oat milk ^buy-milk\n",
            "- [ ] #task Fix the sink ^fix-sink\n",
            "  - **First Steps**\n",
            "    - gather parts\n",
            "  - **Second Steps**\n",
            "- [x] #task Done already ^done-old\n",
        ),
    );
    write_file(
        &vault.join("dev.md"),
        concat!(
            "---\n",
            "type: [[project]]\n",
            "status: active\n",
            "---\n",
            "# Dev\n",
            "\n",
            "- [ ] #task Ship the release ^ship-it\n",
        ),
    );
    write_file(
        &vault.join("2026/20260601.md"),
        concat!(
            "# 2026-06-01\n",
            "\n",
            "## Pomodoros\n",
            "\n",
            "- [ ] (0900-0930) Morning pages\n",
            "- [ ] () — DEEP WORK\n",
            "- [x] (0700-0730) Done early\n",
        ),
    );
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join("plugins/alpha")).expect("repo alpha");
    fs::create_dir_all(repo.join("plugins/beta")).expect("repo beta");
    write_file(&repo.join("plugins/README.md"), "# plugins\n");
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        concat!(
            "properties:\n",
            "  - name: priority\n",
            "    values: priority\n",
            "    schedules: scheduled\n",
            "    levels:\n",
            "      - label: P1\n",
            "        value: high\n",
            "        min_days: 2\n",
            "        max_days: 7\n",
            "      - label: P2\n",
            "        value: medium\n",
            "        min_days: 8\n",
            "        max_days: 30\n",
        ),
    );
    Fixture {
        _temp: temp,
        vault,
        repo,
        config,
    }
}

/// Run `bob __complete` over shell words with the fixture vault.
fn complete(fixture: &Fixture, words: &[&str]) -> Output {
    complete_with_env(fixture, words, &[])
}

fn complete_with_env(
    fixture: &Fixture,
    words: &[&str],
    env: &[(&str, &str)],
) -> Output {
    complete_with_shell(fixture, "zsh", words, env)
}

fn complete_with_shell(
    fixture: &Fixture,
    shell: &str,
    words: &[&str],
    env: &[(&str, &str)],
) -> Output {
    let mut command = bob_completion_command();
    command
        .arg("__complete")
        .arg(shell)
        .arg("--protocol")
        .arg("1")
        .arg("--")
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", BOB_NOW)
        .env("BOB_CONFIG_FILE", &fixture.config);
    for (key, value) in env {
        command.env(key, value);
    }
    for word in words {
        command.arg(word);
    }
    command.output().expect("run bob __complete")
}

fn rows(output: &Output) -> Vec<Vec<String>> {
    stdout(output)
        .lines()
        .filter(|line| !line.starts_with('!'))
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect()
}

fn directives(output: &Output) -> Vec<String> {
    stdout(output)
        .lines()
        .filter(|line| line.starts_with('!'))
        .map(str::to_string)
        .collect()
}

fn values(output: &Output) -> Vec<String> {
    rows(output).iter().map(|row| row[0].clone()).collect()
}

#[test]
fn routes_are_grouped_in_scan_order() {
    let fixture = fixture();
    let output = complete(&fixture, &["bob", "capture", "--route", ""]);

    assert_success(&output);
    assert!(stderr(&output).is_empty());
    assert_eq!(
        stdout(&output),
        concat!(
            "mac_inbox\tinbox · default capture target\tinbox\tspace\n",
            "cash\tarea\tareas\tspace\n",
            "dev\tproject · active\tprojects\tspace\n",
        )
    );
}

#[test]
fn relation_rename_arguments_complete_catalog_labels_including_hidden() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("relations.md"),
        "- [ ] Source #task ^source\n  - 🪢 **LINKS:** old label [[cash#^buy-milk]]\n",
    );
    write_file(
        &fixture.vault.join(".bob/relations/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-01-01T00:00:00Z\",\"host\":\"apollo\",\"kind\":\"relation_label.hide\",\"key\":\"hidden label\",\"name\":\"hidden label\",\"via\":\"test\"}\n",
    );

    let old = complete(&fixture, &["bob", "relations", "rename", ""]);
    assert_success(&old);
    assert!(
        values(&old).contains(&"old label".to_string()),
        "{}",
        stdout(&old)
    );
    assert!(
        values(&old).contains(&"hidden label".to_string()),
        "{}",
        stdout(&old)
    );

    let new =
        complete(&fixture, &["bob", "relations", "rename", "old label", ""]);
    assert_success(&new);
    assert!(
        values(&new).contains(&"old label".to_string()),
        "{}",
        stdout(&new)
    );
    assert!(
        values(&new).contains(&"hidden label".to_string()),
        "{}",
        stdout(&new)
    );
}

#[test]
fn relation_labels_complete_with_their_meaning_last() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("relations.md"),
        "- [ ] Source #task ^source\n  - 🪢 **LINKS:** builds on [[cash#^buy-milk]]\n",
    );
    write_file(
        &fixture.vault.join(".bob/relations/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-01-01T00:00:00Z\",\"host\":\"apollo\",\"kind\":\"relation_label.describe\",\"key\":\"builds on\",\"name\":\"builds on\",\"description\":\"It starts from the other task's result.\",\"via\":\"test\"}\n",
    );
    for command in ["describe", "hide"] {
        let output = complete(&fixture, &["bob", "relations", command, ""]);
        assert_success(&output);
        assert_eq!(
            stdout(&output),
            "builds on\t1 link · It starts from the other task's result.\trelation labels\tspace\n",
            "{command}"
        );
    }
}

#[test]
fn task_relate_label_omits_hidden_names_that_stay_typeable() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("relations.md"),
        "- [ ] Source #task ^source\n  - 🪢 **LINKS:** old label [[cash#^buy-milk]]\n  - 🪢 **LINKS:** hidden label [[dev#^ship-it]]\n",
    );
    write_file(
        &fixture.vault.join(".bob/relations/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-01-01T00:00:00Z\",\"host\":\"apollo\",\"kind\":\"relation_label.hide\",\"key\":\"hidden label\",\"name\":\"hidden label\",\"via\":\"test\"}\n",
    );

    let relate = complete(&fixture, &["bob", "task", "relate", "--label", ""]);
    assert_success(&relate);
    let relate_values = values(&relate);
    assert!(
        relate_values.contains(&"old label".to_string()),
        "visible labels stay suggested:\n{}",
        stdout(&relate)
    );
    assert!(
        !relate_values.contains(&"hidden label".to_string()),
        "hidden labels must not appear for relate --label:\n{}",
        stdout(&relate)
    );

    let hide = complete(&fixture, &["bob", "relations", "hide", ""]);
    assert_success(&hide);
    assert!(
        values(&hide).contains(&"hidden label".to_string()),
        "hide still completes hidden names:\n{}",
        stdout(&hide)
    );
}

#[test]
fn theme_mutations_and_relation_hide_use_their_catalogs() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("2026/20260531.md"),
        "## Pomodoros\n- [ ] () — FOCUS\n",
    );
    write_file(
        &fixture.vault.join("relations.md"),
        "- [ ] Source #task ^source\n  - 🪢 **LINKS:** inspired by [[cash#^buy-milk]]\n",
    );
    write_file(
        &fixture.vault.join(".bob/relations/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-01-01T00:00:00Z\",\"host\":\"apollo\",\"kind\":\"relation_label.hide\",\"key\":\"hidden label\",\"name\":\"hidden label\",\"via\":\"test\"}\n",
    );

    for args in [
        &["themes", "hide", ""][..],
        &["themes", "unhide", ""],
        &["themes", "color", ""],
        &["themes", "rename", ""],
    ] {
        let output = complete(
            &fixture,
            &["bob"]
                .into_iter()
                .chain(args.iter().copied())
                .collect::<Vec<_>>(),
        );
        assert_success(&output);
        assert!(
            values(&output).contains(&"FOCUS".to_string()),
            "{}",
            stdout(&output)
        );
    }

    for args in [&["relations", "hide", ""][..], &["relations", "unhide", ""]] {
        let output = complete(
            &fixture,
            &["bob"]
                .into_iter()
                .chain(args.iter().copied())
                .collect::<Vec<_>>(),
        );
        assert_success(&output);
        assert!(
            values(&output).contains(&"inspired by".to_string()),
            "{}",
            stdout(&output)
        );
        assert!(
            values(&output).contains(&"hidden label".to_string()),
            "{}",
            stdout(&output)
        );
    }
}

#[test]
fn split_old_offers_themes_and_map_offers_files() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("2026/20260531.md"),
        "## Pomodoros\n- [ ] () — FOCUS\n",
    );
    write_file(
        &fixture.vault.join(".bob/themes/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-01-01T00:00:00Z\",\"host\":\"apollo\",\"kind\":\"theme.hide\",\"key\":\"hidden theme\",\"name\":\"HIDDEN THEME\",\"via\":\"test\"}\n",
    );
    write_file(
        &fixture.vault.join("2026/20260530.md"),
        "## Pomodoros\n- [ ] () — HIDDEN THEME\n",
    );

    let output = complete(&fixture, &["bob", "themes", "split", ""]);
    assert_success(&output);
    let offered = values(&output);
    assert!(
        offered.contains(&"FOCUS".to_string()),
        "split OLD should offer themes: {}",
        stdout(&output)
    );
    assert!(
        offered.contains(&"DEEP WORK".to_string()),
        "split OLD should offer daily themes: {}",
        stdout(&output)
    );
    assert!(
        offered.contains(&"HIDDEN THEME".to_string()),
        "split OLD should offer hidden themes: {}",
        stdout(&output)
    );

    for words in [
        vec!["bob", "themes", "split", "FOCUS", "--map", ""],
        vec!["bob", "themes", "split", "FOCUS", "-m", ""],
    ] {
        let output = complete(&fixture, &words);
        assert_success(&output);
        assert_eq!(
            directives(&output),
            vec!["!files".to_string()],
            "words: {words:?}: {}",
            stdout(&output)
        );
        assert!(rows(&output).is_empty(), "words: {words:?}");
    }
}

#[test]
fn sections_follow_long_short_and_attached_route_forms() {
    let fixture = fixture();
    let expected = concat!(
        "Cash\tH1\tsections in cash\tspace\n",
        "Shopping\tH2\tsections in cash\tspace\n",
        "Ideas\tH2\tsections in cash\tspace\n",
    );
    for words in [
        vec!["bob", "capture", "--route", "cash", "--section", ""],
        vec!["bob", "capture", "-rcash", "--section", ""],
        vec!["bob", "capture", "--route=cash", "--section", ""],
    ] {
        let output = complete(&fixture, &words);
        assert_success(&output);
        assert!(stderr(&output).is_empty(), "words: {words:?}");
        assert_eq!(stdout(&output), expected, "words: {words:?}");
    }
}

#[test]
fn tasks_offer_open_block_ids_with_text() {
    let fixture = fixture();
    for words in [
        vec!["bob", "capture", "--route", "cash", "--task", ""],
        vec!["bob", "capture", "--route=cash", "--task", ""],
        vec![
            "bob",
            "capture-drawers",
            "--route",
            "cash",
            "--block-id",
            "",
        ],
    ] {
        let output = complete(&fixture, &words);
        assert_success(&output);
        assert!(stderr(&output).is_empty(), "words: {words:?}");
        let lines = rows(&output);
        assert_eq!(lines.len(), 2, "words: {words:?}: {lines:?}");
        assert_eq!(lines[0][0], "buy-milk");
        assert_eq!(lines[1][0], "fix-sink");
        for line in &lines {
            assert_eq!(line[2], "tasks in cash", "words: {words:?}");
            assert!(!line[1].is_empty(), "description: {line:?}");
        }
        assert!(
            lines[0][1].contains("oat milk"),
            "unexpected description: {:?}",
            lines[0][1]
        );
    }
}

#[test]
fn drawers_offer_exact_titles() {
    let fixture = fixture();
    let output = complete(
        &fixture,
        &[
            "bob", "capture", "--route", "cash", "--task", "fix-sink",
            "--drawer", "",
        ],
    );

    assert_success(&output);
    assert!(stderr(&output).is_empty());
    assert_eq!(
        stdout(&output),
        concat!(
            "First Steps\t1 item\tdrawers\tspace\n",
            "Second Steps\t\tdrawers\tspace\n",
        )
    );
}

#[test]
fn pomodoro_refs_offer_open_entries() {
    let fixture = fixture();
    let output = complete(
        &fixture,
        &["bob", "capture-pomodoro-name", "--pomodoro-ref", ""],
    );

    assert_success(&output);
    assert!(stderr(&output).is_empty());
    let first = capture_pomodoro_ref("- [ ] (0900-0930) Morning pages", 5);
    let second = capture_pomodoro_ref("- [ ] () — DEEP WORK", 6);
    assert_eq!(
        stdout(&output),
        format!(
            "{first}\t0900-0930 · open\topen Pomodoros\tspace\n\
             {second}\tDEEP WORK\topen Pomodoros\tspace\n",
        )
    );
}

#[test]
fn plugins_come_from_the_repo_checkout() {
    let fixture = fixture();
    let repo = path_str(&fixture.repo).to_string();
    let output = complete(
        &fixture,
        &[
            "bob",
            "plugins",
            "sync",
            "--repo",
            repo.as_str(),
            "--plugin",
            "",
        ],
    );

    assert_success(&output);
    assert!(stderr(&output).is_empty());
    assert_eq!(
        stdout(&output),
        "alpha\t\tplugins\tspace\nbeta\t\tplugins\tspace\n",
    );
}

#[test]
fn levels_come_from_config_in_order() {
    let fixture = fixture();
    let output = complete(&fixture, &["bob", "task", "reroll", "--level", ""]);

    assert_success(&output);
    assert!(stderr(&output).is_empty());
    assert_eq!(
        stdout(&output),
        "P1\t2–7 days\tlabel\tspace\nP2\t8–30 days\tlabel\tspace\n",
    );
}

#[test]
fn task_templates_complete_with_their_names() {
    let fixture = fixture();
    write_file(
        &fixture.config,
        concat!(
            "task_templates:\n",
            "  - {id: week-review, name: Week review, draft: Review}\n",
            "  - {id: walk, draft: Take a walk}\n",
            "  - {id: broken}\n",
        ),
    );
    for member in ["add", "show"] {
        let output = complete(&fixture, &["bob", "templates", member, ""]);
        assert_success(&output);
        assert!(stderr(&output).is_empty(), "{member}");
        assert_eq!(
            stdout(&output),
            "week-review\tWeek review\ttask templates\tspace\n\
             walk\twalk\ttask templates\tspace\n",
        );
    }
    let routes = complete(&fixture, &["bob", "templates", "add", "-i", ""]);
    assert!(values(&routes).contains(&"cash".to_string()));
}

#[test]
fn vault_notes_answer_files_in() {
    let fixture = fixture();
    for words in [
        vec!["bob", "query", "--tasks-note", ""],
        vec!["bob", "query", "--origin", ""],
    ] {
        let output = complete(&fixture, &words);
        assert_success(&output);
        assert!(stderr(&output).is_empty(), "words: {words:?}");
        assert_eq!(
            directives(&output),
            vec![format!("!files-in {}\t*.md", fixture.vault.display())]
        );
        assert!(values(&output).is_empty());
    }
}

#[test]
fn missing_prerequisites_name_the_flag() {
    let fixture = fixture();
    let output = complete(&fixture, &["bob", "capture", "--section", ""]);
    assert_success(&output);
    assert_eq!(stdout(&output), "!message pass --route first\n");

    let output = complete(
        &fixture,
        &["bob", "capture", "--route", "cash", "--drawer", ""],
    );
    assert_success(&output);
    assert_eq!(stdout(&output), "!message pass --task first\n");
}

#[test]
fn unknown_route_offers_nothing() {
    let fixture = fixture();
    let output = complete(
        &fixture,
        &["bob", "capture", "--route", "nope", "--section", ""],
    );
    assert_success(&output);
    assert!(stdout(&output).is_empty());
}

#[test]
fn deadline_override_keeps_working() {
    let fixture = fixture();
    for deadline in ["5000", "abc", "0"] {
        let output = complete_with_env(
            &fixture,
            &["bob", "capture", "--route", ""],
            &[("BOB_COMPLETE_DEADLINE_MS", deadline)],
        );
        assert_success(&output);
        assert!(
            values(&output).contains(&"cash".to_string()),
            "deadline {deadline}: {}",
            stdout(&output)
        );
    }
}

#[test]
fn vault_slots_stay_fast() {
    let fixture = fixture();
    let mut elapsed_ms = Vec::new();
    for _ in 0..11 {
        let started = Instant::now();
        let output = complete(
            &fixture,
            &["bob", "capture", "--route", "cash", "--task", ""],
        );
        assert_success(&output);
        elapsed_ms.push(started.elapsed().as_millis());
    }
    elapsed_ms.sort_unstable();
    let p50 = elapsed_ms[elapsed_ms.len() / 2];
    // Warn-only: vault slots should answer p50 ≤ 30 ms on the
    // fixture. This never fails; it records the number.
    if p50 > 30 {
        eprintln!("warning: vault completion p50 is {p50}ms (> 30ms)");
    }
}

/// Completion never writes: run every vault slot against a
/// write-locked vault with a recording fake `git` on PATH and empty
/// XDG directories, then prove the tree, `git`, and XDG are
/// untouched.
#[test]
fn completion_is_read_only() {
    let fixture = fixture();
    let snapshot = tree_hashes(&fixture.vault);

    // Write-lock the vault (best effort outside unix). Keep the
    // guard alive for the whole probe so Drop restores owner write
    // even if an assertion panics.
    let _lock = lock_tree(&fixture.vault);

    let probe = TempDir::new("bob-cli-complete-readonly");
    let git_log = probe.path().join("git-calls.log");
    let fake_bin = probe.path().join("bin");
    fs::create_dir_all(&fake_bin).expect("fake bin");
    write_executable(
        &fake_bin.join("git"),
        &format!(
            "#!/bin/sh\necho called >> {}\nexit 1\n",
            shell_single_quote(path_str(&git_log))
        ),
    );
    let path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let xdg_data = probe.path().join("data");
    let xdg_cache = probe.path().join("cache");
    let xdg_config = probe.path().join("config");
    let home = probe.path().join("home");
    for directory in [&xdg_data, &xdg_cache, &xdg_config, &home] {
        fs::create_dir_all(directory).expect("xdg dir");
    }

    let repo = path_str(&fixture.repo).to_string();
    let slots: Vec<Vec<String>> = vec![
        vec!["bob", "capture", "--route", ""],
        vec!["bob", "capture", "--route", "cash", "--section", ""],
        vec!["bob", "capture", "--route", "cash", "--task", ""],
        vec![
            "bob", "capture", "--route", "cash", "--task", "fix-sink",
            "--drawer", "",
        ],
        vec![
            "bob",
            "capture-drawers",
            "--route",
            "cash",
            "--block-id",
            "",
        ],
        vec!["bob", "capture-pomodoro-name", "--pomodoro-ref", ""],
        vec![
            "bob",
            "plugins",
            "sync",
            "--repo",
            repo.as_str(),
            "--plugin",
            "",
        ],
        vec!["bob", "task", "reroll", "--level", ""],
        vec!["bob", "query", "--tasks-note", ""],
        vec!["bob", "query", "--origin", ""],
        vec!["bob", "capture", "--route=cash", "--task", ""],
        vec!["bob", "capture", "fix", ""],
        vec!["bob", "capture", "fix", "it", "@"],
        vec!["bob", "capture", "fix", "it", "@dev:"],
        vec!["bob", "capture", "fix", "it", "@cash#"],
        vec!["bob", "capture", "@cash+fix-sink#"],
        vec!["bob", "capture", "^"],
        vec!["bob", "capture", "=#"],
        vec!["bob", "capture", "--gap-note", ""],
        vec!["bob", "gaps", "note", "--", ""],
        vec!["bob", "capture-parse", "fix", "it", "@dev:"],
        vec!["bob", "capture-rewrite", "fix", "it", "@dev:"],
    ]
    .into_iter()
    .map(|words| words.iter().map(|word| word.to_string()).collect())
    .collect();

    for words in &slots {
        let word_refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut command = bob_completion_command();
        command
            .arg("__complete")
            .arg("zsh")
            .arg("--protocol")
            .arg("1")
            .arg("--")
            .env("BOB_DIR", &fixture.vault)
            .env("BOB_NOW", BOB_NOW)
            .env("BOB_CONFIG_FILE", &fixture.config)
            .env("PATH", &path)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &xdg_data)
            .env("XDG_CACHE_HOME", &xdg_cache)
            .env("XDG_CONFIG_HOME", &xdg_config);
        for word in &word_refs {
            command.arg(word);
        }
        let output = command.output().expect("run bob __complete");
        assert_success(&output);
        assert!(
            stderr(&output).is_empty(),
            "words {words:?}: {}",
            stderr(&output)
        );
        let unexpected_cache_files =
            unexpected_completion_cache_files(&xdg_cache);
        assert!(
            unexpected_cache_files.is_empty(),
            "completion for {words:?} wrote unexpected cache files: {}",
            unexpected_cache_files
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    assert_eq!(
        tree_hashes(&fixture.vault),
        snapshot,
        "completion modified the vault"
    );
    assert!(!git_log.exists(), "completion spawned git");
    for directory in [&xdg_data, &xdg_config, &home] {
        assert!(
            is_empty_dir(directory),
            "completion wrote to {}",
            directory.display()
        );
    }
}

/// The lock guard restores owner write, and `TempDir` drop then
/// removes the fixture even after it was 0555/0444.
#[cfg(unix)]
#[test]
fn locked_vault_fixture_is_removed_after_guard_and_tempdir_drop() {
    let fixture = fixture();
    let root = fixture._temp.path().to_path_buf();
    let vault = fixture.vault.clone();
    let lock = lock_tree(&vault);
    assert!(vault.exists());
    drop(lock);
    drop(fixture);
    assert!(!root.exists(), "locked fixture leaked: {}", root.display());
}

fn tree_hashes(root: &Path) -> HashMap<PathBuf, String> {
    let mut hashes = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let entries = fs::read_dir(&directory).expect("read vault directory");
        for entry in entries {
            let entry = entry.expect("vault entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("vault prefix")
                    .to_path_buf();
                hashes.insert(relative, sha256_file(&path));
            }
        }
    }
    hashes
}

fn unexpected_completion_cache_files(root: &Path) -> Vec<PathBuf> {
    tree_hashes(root)
        .into_keys()
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            !(path.parent() == Some(Path::new("bob-cli/themes"))
                && (name == "catalog-v1.json"
                    || name == "known-keys-v1.json"
                    || (name.starts_with("completion-v1-")
                        && name.ends_with(".json"))))
        })
        .collect()
}

/// Restores owner write (`0755` directories, `0644` files) on drop.
#[must_use = "keep the lock alive so Drop restores owner write"]
struct TreeLock {
    root: PathBuf,
}

impl Drop for TreeLock {
    fn drop(&mut self) {
        restore_tree(&self.root);
    }
}

/// Write-lock every real directory (`0555`) and file (`0444`) under
/// `root`. The returned guard restores owner write when it drops.
#[cfg(unix)]
#[must_use = "keep the lock alive so Drop restores owner write"]
fn lock_tree(root: &Path) -> TreeLock {
    let lock = TreeLock {
        root: root.to_path_buf(),
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    collect_real_nodes(root, &mut dirs, &mut files);
    for file in &files {
        set_mode_nofollow(file, 0o444)
            .unwrap_or_else(|error| panic!("lock {}: {error}", file.display()));
    }
    for dir in &dirs {
        set_mode_nofollow(dir, 0o555)
            .unwrap_or_else(|error| panic!("lock {}: {error}", dir.display()));
    }
    lock
}

#[cfg(not(unix))]
#[must_use = "keep the lock alive so Drop restores owner write"]
fn lock_tree(root: &Path) -> TreeLock {
    TreeLock {
        root: root.to_path_buf(),
    }
}

#[cfg(unix)]
fn restore_tree(root: &Path) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    collect_real_nodes(root, &mut dirs, &mut files);
    for dir in &dirs {
        let _ = set_mode_nofollow(dir, 0o755);
    }
    for file in &files {
        let _ = set_mode_nofollow(file, 0o644);
    }
}

#[cfg(not(unix))]
fn restore_tree(_root: &Path) {}

/// Collect real files and directories under `root`, skipping
/// symlinks instead of following them.
#[cfg(unix)]
fn collect_real_nodes(
    root: &Path,
    dirs: &mut Vec<PathBuf>,
    files: &mut Vec<PathBuf>,
) {
    let meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(_) => return,
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        dirs.push(root.to_path_buf());
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                collect_real_nodes(&entry.path(), dirs, files);
            }
        }
    } else {
        files.push(root.to_path_buf());
    }
}

fn is_empty_dir(directory: &Path) -> bool {
    let mut stack = vec![directory.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                stack.push(entry_path);
            } else {
                return false;
            }
        }
    }
    true
}

#[test]
fn relation_label_completion_notes_close_consequences() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("relations.md"),
        "- [ ] Source #task ^source\n  - 🪢 **LINKS:** duplicate of [[cash#^buy-milk]] • implemented by [[cash#^fix-sink]] • implements [[cash#^fix-sink]]\n",
    );
    write_file(
        &fixture.config,
        concat!(
            "properties:\n",
            "  - name: priority\n",
            "    values: priority\n",
            "    schedules: scheduled\n",
            "    levels:\n",
            "      - label: P1\n",
            "        value: high\n",
            "        min_days: 2\n",
            "        max_days: 7\n",
            "      - label: P2\n",
            "        value: medium\n",
            "        min_days: 8\n",
            "        max_days: 30\n",
            "relations:\n",
            "  cancel_labels:\n",
            "    - {label: duplicate of, dependents: move}\n",
            "  complete_labels:\n",
            "    - {label: implemented by, dependents: move}\n",
        ),
    );

    let output = complete(&fixture, &["bob", "relations", "hide", ""]);
    assert_success(&output);
    let all = rows(&output);
    let cancel = all
        .iter()
        .find(|row| row[0] == "duplicate of")
        .expect("cancel label row");
    assert_eq!(cancel[1], "1 link · cancels source · moves dependents");
    let complete = all
        .iter()
        .find(|row| row[0] == "implemented by")
        .expect("complete label row");
    assert_eq!(complete[1], "1 link · completes source · moves dependents");
    let plain = all
        .iter()
        .find(|row| row[0] == "implements")
        .expect("plain label row");
    assert_eq!(plain[1], "1 link");
}

#[test]
fn records_update_completion_uses_retained_type() {
    let fixture = fixture();
    // Albums are the only source of record schemas; the fixture vault
    // already carries a properties config, which stays untouched.
    write_file(
        &fixture.vault.join("eat.md"),
        concat!(
            "---\n",
            "parent: \"[[cash]]\"\n",
            "type: [[album]]\n",
            "summary: Restaurants.\n",
            "emoji: \"🍽️\"\n",
            "record:\n",
            "  noun: restaurant\n",
            "  label: Restaurant\n",
            "  dated_notes: true\n",
            "  fields:\n",
            "    status:\n",
            "      required: true\n",
            "      values:\n",
            "        to_try: \"To try\"\n",
            "        liked: \"Liked\"\n",
            "    category:\n",
            "      required: true\n",
            "      suggest: true\n",
            "    location:\n",
            "      suggest: true\n",
            "    visited:\n",
            "      values: date\n",
            "---\n",
            "\n",
            "# Eat\n",
        ),
    );
    fs::create_dir_all(fixture.vault.join("eat")).expect("eat folder");
    write_file(
        &fixture.vault.join("eat/ninja_sushi.md"),
        "---\ntitle: Ninja Sushi\ntype: \"[[restaurant]]\"\nstatus: to_try\ncategory: Sushi\nlocation: Clark\n---\n## Notes\n",
    );
    write_file(
        &fixture.vault.join("eat/ramen_nagi.md"),
        "---\ntitle: Ramen Nagi\ntype: \"[[restaurant]]\"\nstatus: liked\ncategory: \"Ramen Shop\"\nlocation: \"[[Westfield]]\"\n---\n## Notes\n",
    );
    write_file(
        &fixture.vault.join("eat/cafe.md"),
        "---\ntitle: Café\ntype: \"[[restaurant]]\"\nstatus: liked\ncategory: \"Café\"\nlocation: Clark\n---\n## Notes\n",
    );

    let types = complete(&fixture, &["bob", "records", "update", ""]);
    assert_success(&types);
    assert!(
        values(&types).contains(&"restaurant".to_string()),
        "{}",
        stdout(&types)
    );

    let stems =
        complete(&fixture, &["bob", "records", "update", "restaurant", ""]);
    assert_success(&stems);
    for stem in ["ninja_sushi", "ramen_nagi", "cafe"] {
        assert!(
            values(&stems).contains(&stem.to_string()),
            "stems: {}",
            stdout(&stems)
        );
    }

    let prior = complete(
        &fixture,
        &["bob", "records", "update", "-f", "json", "restaurant", ""],
    );
    assert_success(&prior);
    assert!(
        values(&prior).contains(&"ninja_sushi".to_string()),
        "prior options retain TYPE: {}",
        stdout(&prior)
    );

    for set_words in [
        vec![
            "bob",
            "records",
            "update",
            "restaurant",
            "ninja_sushi",
            "-s",
            "",
        ],
        vec![
            "bob",
            "records",
            "update",
            "restaurant",
            "ninja_sushi",
            "--set",
            "",
        ],
    ] {
        let output = complete(&fixture, &set_words);
        assert_success(&output);
        for key in ["status=", "category=", "location=", "visited="] {
            assert!(
                values(&output).contains(&key.to_string()),
                "words {set_words:?}: {}",
                stdout(&output)
            );
        }
        for value in [
            "status=liked",
            "status=to_try",
            "visited=today",
            "visited=yesterday",
        ] {
            assert!(
                values(&output).contains(&value.to_string()),
                "words {set_words:?}: {}",
                stdout(&output)
            );
        }
        for suggestion in [
            "category=Ramen Shop",
            "category=Café",
            "location=[[Westfield]]",
        ] {
            assert!(
                values(&output).contains(&suggestion.to_string()),
                "quoting {suggestion} in {set_words:?}: {}",
                stdout(&output)
            );
        }
    }

    let new_sets = complete(
        &fixture,
        &["bob", "records", "new", "restaurant", "Title", "-s", ""],
    );
    assert_success(&new_sets);
    assert!(
        values(&new_sets).contains(&"status=".to_string()),
        "new reuses KEY=VALUE: {}",
        stdout(&new_sets)
    );

    let attached = complete(
        &fixture,
        &[
            "bob",
            "records",
            "update",
            "restaurant",
            "ninja_sushi",
            "--set=status=",
        ],
    );
    assert_success(&attached);
    assert!(
        values(&attached).contains(&"status=liked".to_string()),
        "attached: {}",
        stdout(&attached)
    );

    let missing = complete(&fixture, &["bob", "records", "update", "-s", ""]);
    assert_success(&missing);
    assert_eq!(stdout(&missing), "!message pass TYPE first\n");

    let invalid = complete(&fixture, &["bob", "records", "update", "nope", ""]);
    assert_success(&invalid);
    assert!(
        stdout(&invalid).is_empty(),
        "invalid TYPE scans nothing: {}",
        stdout(&invalid)
    );

    let snapshot = tree_hashes(&fixture.vault);
    let lock = lock_tree(&fixture.vault);
    let locked =
        complete(&fixture, &["bob", "records", "update", "restaurant", ""]);
    assert_success(&locked);
    assert!(values(&locked).contains(&"ninja_sushi".to_string()));
    drop(lock);
    assert_eq!(
        tree_hashes(&fixture.vault),
        snapshot,
        "completion wrote to the vault"
    );
}

#[test]
fn ref_reparent_completes_references_and_eligible_parents_by_form() {
    let fixture = fixture();
    let dev =
        fs::read_to_string(fixture.vault.join("dev.md")).expect("dev note");
    fs::write(
        fixture.vault.join("dev.md"),
        dev.replace(
            "status: active\n",
            "status: active\nproject_name_aliases: [\"dev alias\"]\n",
        ),
    )
    .expect("add project alias");
    write_file(
        &fixture.vault.join("ref/papers/one.md"),
        "---\ntitle: One Paper\nstatus: ready\n---\n# One Paper\n",
    );
    write_file(
        &fixture.vault.join("ref/papers/two.md"),
        "---\ntitle: Two Paper\nstatus: ready\n---\n# Two Paper\n",
    );

    let first_ref = complete(&fixture, &["bob", "ref", "reparent", ""]);
    assert_success(&first_ref);
    assert!(
        values(&first_ref).contains(&"ref/papers/one.md".to_string()),
        "{}",
        stdout(&first_ref)
    );
    assert!(
        !values(&first_ref).contains(&"cash".to_string()),
        "{}",
        stdout(&first_ref)
    );

    let second_single = complete(
        &fixture,
        &["bob", "ref", "reparent", "ref/papers/one.md", ""],
    );
    assert_success(&second_single);
    assert!(
        values(&second_single).contains(&"cash".to_string()),
        "{}",
        stdout(&second_single)
    );
    assert!(
        values(&second_single).contains(&"dev alias".to_string()),
        "{}",
        stdout(&second_single)
    );
    assert!(
        !values(&second_single).contains(&"ref/papers/two.md".to_string()),
        "{}",
        stdout(&second_single)
    );

    let batch_parent =
        complete(&fixture, &["bob", "ref", "reparent", "-P", ""]);
    assert_success(&batch_parent);
    assert!(
        values(&batch_parent).contains(&"cash".to_string()),
        "{}",
        stdout(&batch_parent)
    );
    assert!(
        values(&batch_parent).contains(&"dev alias".to_string()),
        "{}",
        stdout(&batch_parent)
    );

    let short_attached = complete(&fixture, &["bob", "ref", "reparent", "-Pc"]);
    assert_success(&short_attached);
    assert_eq!(directives(&short_attached), vec!["!prefix 2"]);
    assert!(values(&short_attached).contains(&"cash".to_string()));
    let long_attached =
        complete(&fixture, &["bob", "ref", "reparent", "--parent=c"]);
    assert_success(&long_attached);
    assert_eq!(directives(&long_attached), vec!["!prefix 9"]);
    assert!(values(&long_attached).contains(&"cash".to_string()));

    let batch_ref =
        complete(&fixture, &["bob", "ref", "reparent", "-P", "cash", ""]);
    assert_success(&batch_ref);
    assert!(
        values(&batch_ref).contains(&"ref/papers/one.md".to_string()),
        "{}",
        stdout(&batch_ref)
    );
    assert!(
        !values(&batch_ref).contains(&"cash".to_string()),
        "{}",
        stdout(&batch_ref)
    );

    let bash_parent = complete_with_shell(
        &fixture,
        "bash",
        &["bob", "ref", "reparent", "ref/papers/one.md", ""],
        &[],
    );
    assert_success(&bash_parent);
    assert!(
        values(&bash_parent).contains(&"dev alias".to_string()),
        "{}",
        stdout(&bash_parent)
    );

    fs::create_dir_all(fixture.vault.join("custom")).expect("custom ref dir");
    write_file(
        &fixture.vault.join("custom/alternate.md"),
        "---\ntitle: Alternate\nstatus: ready\n---\n# Alternate\n",
    );
    let overridden_ref = complete_with_env(
        &fixture,
        &["bob", "ref", "reparent", "-r", "custom", ""],
        &[],
    );
    assert_success(&overridden_ref);
    assert!(
        values(&overridden_ref).contains(&"custom/alternate.md".to_string()),
        "{}",
        stdout(&overridden_ref)
    );
}

#[test]
fn record_providers_use_the_explicit_vaults_album_registry() {
    let fixture = fixture();
    let explicit_vault = fixture._temp.path().join("explicit-vault");
    write_file(&fixture.config, "\n");

    for (vault, noun, label, title, choice, choice_label, stem) in [
        (
            &fixture.vault,
            "movie",
            "Film",
            "Films",
            "watched",
            "Watched",
            "env_film",
        ),
        (
            &explicit_vault,
            "restaurant",
            "Restaurant",
            "Restaurants",
            "liked",
            "Liked",
            "explicit_place",
        ),
    ] {
        write_file(
            &vault.join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        );
        write_file(
            &vault.join("eat.md"),
            &format!(
                "---\nparent: \"[[body]]\"\ntype: [[album]]\nrecord:\n  noun: {noun}\n  label: {label}\n  fields:\n    status:\n      values:\n        {choice}: \"{choice_label}\"\n---\n# {title}\n"
            ),
        );
        write_file(
            &vault.join(format!("eat/{stem}.md")),
            &format!(
                "---\nparent: \"[[eat]]\"\ntype: \"[[record]]\"\nstatus: {choice}\n---\n# {stem}\n"
            ),
        );
    }

    let types = complete(
        &fixture,
        &[
            "bob",
            "records",
            "update",
            "--bob-dir",
            explicit_vault.to_str().unwrap(),
            "",
        ],
    );
    assert_success(&types);
    assert!(values(&types).contains(&"restaurant".to_string()));
    assert!(!values(&types).contains(&"movie".to_string()));

    let stems = complete(
        &fixture,
        &[
            "bob",
            "records",
            "update",
            "--bob-dir",
            explicit_vault.to_str().unwrap(),
            "eat",
            "",
        ],
    );
    assert_success(&stems);
    assert!(values(&stems).contains(&"explicit_place".to_string()));
    assert!(!values(&stems).contains(&"env_film".to_string()));

    let sets = complete(
        &fixture,
        &[
            "bob",
            "records",
            "update",
            "--bob-dir",
            explicit_vault.to_str().unwrap(),
            "eat",
            "explicit_place",
            "--set",
            "",
        ],
    );
    assert_success(&sets);
    assert!(values(&sets).contains(&"status=liked".to_string()));
    assert!(!values(&sets).contains(&"status=watched".to_string()));

    let before = tree_hashes(&explicit_vault);
    let lock = lock_tree(&explicit_vault);
    let locked = complete(
        &fixture,
        &[
            "bob",
            "records",
            "update",
            "--bob-dir",
            explicit_vault.to_str().unwrap(),
            "eat",
            "",
        ],
    );
    assert_success(&locked);
    assert!(values(&locked).contains(&"explicit_place".to_string()));
    drop(lock);
    assert_eq!(tree_hashes(&explicit_vault), before);
}

#[test]
fn albums_list_area_flag_completes_non_root_area_notes() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("root.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Root\n",
    );
    write_file(
        &fixture.vault.join("body.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Body\n",
    );
    write_file(
        &fixture.vault.join("sub/health.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[body]]\"\n---\n\n# Health\n",
    );
    write_file(
        &fixture.vault.join("notes.md"),
        "---\ntype: \"[[note]]\"\n---\n\n# Notes\n",
    );

    let out = complete(&fixture, &["bob", "albums", "list", "-a", ""]);
    assert_success(&out);
    let suggested = values(&out);
    assert!(
        suggested.iter().any(|v| v == "body"),
        "expected area body in {suggested:?}"
    );
    assert!(
        suggested.iter().any(|v| v == "health" || v == "sub/health"),
        "expected child area health in {suggested:?}"
    );
    assert!(
        !suggested.iter().any(|v| v == "root"),
        "root must not appear as an area filter candidate: {suggested:?}"
    );
    assert!(
        !suggested.iter().any(|v| v == "notes"),
        "non-area notes must not appear: {suggested:?}"
    );
}
