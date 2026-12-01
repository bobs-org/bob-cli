use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");
const NOTE_NS: &str = "ref-note-facts";
const TASK_NS: &str = "ref-task-facts";

fn vault_str(harness: &Harness) -> &str {
    harness.vault().to_str().expect("UTF-8 test vault path")
}

fn list_args(vault: &str) -> [&str; 9] {
    ["ref", "list", "-A", "-R", "all", "-b", vault, "-f", "json"]
}

fn age_all(harness: &Harness, names: &[&str]) {
    for name in names {
        harness.age_file(&harness.vault().join(name));
    }
}

fn write_alpha(harness: &Harness, extra_front: &str) {
    harness.write(
        "ref/papers/alpha.md",
        format!(
            "---\nid: alpha\ntitle: Alpha Paper\nstatus: queued\nsource_url: https://example.com/alpha\n{extra_front}---\n\n# Alpha Paper\n"
        ),
    );
}

fn write_task(harness: &Harness, relative: &str, line: &str) {
    harness.write(relative, format!("# Host\n\n{line}\n"));
}

fn refs(stdout: &[u8]) -> Vec<Value> {
    let value: Value = serde_json::from_slice(stdout).expect("ref list JSON");
    value["refs"].as_array().cloned().unwrap_or_default()
}

fn ref_row(stdout: &[u8], path: &str) -> Value {
    refs(stdout)
        .into_iter()
        .find(|row| row["path"] == path)
        .unwrap_or_else(|| panic!("missing ref {path}"))
}

fn ref_paths(stdout: &[u8]) -> Vec<String> {
    refs(stdout)
        .iter()
        .filter_map(|row| row["path"].as_str().map(str::to_string))
        .collect()
}

fn poison_title(
    harness: &Harness,
    cache: &Path,
    relative: &str,
    sentinel: &str,
) {
    let mut envelope = harness.read_envelope(cache);
    envelope["files"][relative]["facts"][0]["front"]["values"]["title"] =
        serde_json::json!({"Str": sentinel});
    fs::write(cache, serde_json::to_vec(&envelope).unwrap())
        .expect("write poisoned note cache");
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    age_all(&harness, &["ref/papers/alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(
        ref_row(&cold.stdout, "ref/papers/alpha.md")["title"],
        "Alpha Paper"
    );

    let cache = harness.cache_file(NOTE_NS);
    assert!(cache.exists(), "ref-note-facts cache was written");
    assert!(
        harness.cache_file(TASK_NS).exists(),
        "ref-task-facts cache was written"
    );
    poison_title(
        &harness,
        &cache,
        "ref/papers/alpha.md",
        "POISONED CACHE SENTINEL",
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        ref_row(&warm.stdout, "ref/papers/alpha.md")["title"],
        "POISONED CACHE SENTINEL"
    );

    let before_bypass = fs::read(&cache).expect("poisoned cache bytes");
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert!(
        bypass.status.success(),
        "{}",
        String::from_utf8_lossy(&bypass.stderr)
    );
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(cache).unwrap(), before_bypass);
}

#[test]
fn copied_binary_rejects_facts_from_both_namespaces() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    write_task(
        &harness,
        "mac_inbox.md",
        "- [ ] #task #ref [[ref/papers/alpha]] ^ref-alpha",
    );
    age_all(&harness, &["ref/papers/alpha.md", "mac_inbox.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(first.status.success());
    let note_cache = harness.cache_file(NOTE_NS);
    let task_cache = harness.cache_file(TASK_NS);
    let first_note_build =
        harness.read_envelope(&note_cache)["build"]["executable"].clone();
    let first_task_build =
        harness.read_envelope(&task_cache)["build"]["executable"].clone();
    poison_title(
        &harness,
        &note_cache,
        "ref/papers/alpha.md",
        "POISONED CACHE SENTINEL",
    );
    harness.poison_fact(
        &task_cache,
        "mac_inbox.md",
        0,
        "candidates.0.raw",
        "- [ ] POISONED TASK SENTINEL",
    );

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-copy");
    let rebuilt = harness.run(&copied, &args, false);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&first, &rebuilt);
    let note_envelope = harness.read_envelope(&note_cache);
    let task_envelope = harness.read_envelope(&task_cache);
    assert_ne!(note_envelope["build"]["executable"], first_note_build);
    assert_ne!(task_envelope["build"]["executable"], first_task_build);
    assert!(
        !note_envelope
            .to_string()
            .contains("POISONED CACHE SENTINEL"),
        "copied binary rebuilt note facts"
    );
    assert!(
        !task_envelope.to_string().contains("POISONED TASK SENTINEL"),
        "copied binary rebuilt task facts"
    );
}

#[test]
fn reading_task_edit_rehydrates_untouched_reference() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    write_task(
        &harness,
        "mac_inbox.md",
        "- [ ] #task #ref [[ref/papers/alpha]] ^ref-alpha",
    );
    age_all(&harness, &["ref/papers/alpha.md", "mac_inbox.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    let row = ref_row(&cold.stdout, "ref/papers/alpha.md");
    assert_eq!(row["reading_state"], "queued");
    assert_eq!(row["task"]["mark"], " ");

    write_task(
        &harness,
        "mac_inbox.md",
        "- [x] #task #ref [[ref/papers/alpha]] ^ref-alpha [completion:: 2026-07-09]",
    );
    harness.age_file(&harness.vault().join("mac_inbox.md"));
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    let warm_row = ref_row(&warm.stdout, "ref/papers/alpha.md");
    assert_eq!(warm_row["reading_state"], "finished");
    assert_eq!(warm_row["task"]["mark"], "x");
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn family_deletion_and_identity_collision_use_warm_note_facts() {
    let harness = Harness::new();
    write_alpha(&harness, "source_pdf: \"[[lib/alpha.pdf]]\"\n");
    harness.write(
        "ref/papers/alpha__v2.md",
        "---\nid: alpha__v2\ntitle: Alpha v2\nstatus: queued\nsource_url: https://example.com/other\nearlier:\n  - \"[[ref/papers/alpha|v1]]\"\n---\n\n# Alpha v2\n",
    );
    harness.write(
        "ref/papers/twin.md",
        "---\nid: twin\ntitle: Twin\nstatus: queued\nsource_url: https://example.com/alpha\n---\n\n# Twin\n",
    );
    age_all(
        &harness,
        &[
            "ref/papers/alpha.md",
            "ref/papers/alpha__v2.md",
            "ref/papers/twin.md",
        ],
    );

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cold_doc: Value =
        serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert_eq!(cold_doc["hidden"]["superseded"], 1);
    assert!(!ref_paths(&cold.stdout)
        .iter()
        .any(|path| path == "ref/papers/twin.md"));
    assert_eq!(
        ref_row(&cold.stdout, "ref/papers/alpha__v2.md")["reading"],
        2
    );

    fs::remove_file(harness.vault().join("ref/papers/alpha.md"))
        .expect("delete family root");
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(warm.status.success());
    let warm_doc: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert_eq!(warm_doc["hidden"]["superseded"], 0);
    let paths = ref_paths(&warm.stdout);
    assert!(!paths.iter().any(|path| path == "ref/papers/alpha.md"));
    assert!(paths.iter().any(|path| path == "ref/papers/twin.md"));
    let twin_warm = ref_row(&warm.stdout, "ref/papers/twin.md");
    assert!(twin_warm["superseded_by"].is_null());
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn archive_pairing_updates_residence_from_warm_facts() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    harness.write(
        "dev.md",
        "---\ntype: \"[[area]]\"\ndone_tasks: \"[[done/dev_done]]\"\n---\n# Dev\n",
    );
    harness.write(
        "done/dev_done.md",
        "---\nparent: \"[[dev]]\"\n---\n# Archived\n\n- [x] #task #ref [[ref/papers/alpha]] ^ref-alpha\n",
    );
    age_all(
        &harness,
        &["ref/papers/alpha.md", "dev.md", "done/dev_done.md"],
    );

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let row = ref_row(&cold.stdout, "ref/papers/alpha.md");
    assert_eq!(row["task"]["archived"], true);
    assert_eq!(row["parent"], "dev");
    let note_cache = harness.cache_file(NOTE_NS);
    poison_title(
        &harness,
        &note_cache,
        "ref/papers/alpha.md",
        "POISONED CACHE SENTINEL",
    );

    harness.write("dev.md", "---\ntype: \"[[area]]\"\n---\n# Dev\n");
    harness.write(
        "work.md",
        "---\ntype: \"[[area]]\"\ndone_tasks: \"[[done/dev_done]]\"\n---\n# Work\n",
    );
    harness.write(
        "done/dev_done.md",
        "---\nparent: \"[[work]]\"\n---\n# Archived\n\n- [x] #task #ref [[ref/papers/alpha]] ^ref-alpha\n",
    );
    harness.age_file(&harness.vault().join("dev.md"));
    harness.age_file(&harness.vault().join("work.md"));
    harness.age_file(&harness.vault().join("done/dev_done.md"));
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    let warm_row = ref_row(&warm.stdout, "ref/papers/alpha.md");
    assert_eq!(warm_row["parent"], "work");
    assert_eq!(warm_row["title"], "POISONED CACHE SENTINEL");
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    let bypass_row = ref_row(&bypass.stdout, "ref/papers/alpha.md");
    assert_eq!(bypass_row["parent"], "work");
    assert_eq!(bypass_row["title"], "Alpha Paper");
    assert_eq!(bypass_row["task"]["archived"], true);
}

#[test]
fn configured_ref_root_outside_the_vault_still_indexes() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    let external = harness.vault().parent().unwrap().join("ext-ref");
    fs::create_dir_all(external.join("papers")).expect("external ref dir");
    fs::write(
        external.join("papers/outside.md"),
        "---\nid: outside\ntitle: Outside Paper\nstatus: queued\n---\n\n# Outside Paper\n",
    )
    .expect("write external note");

    let vault = vault_str(&harness).to_string();
    let external_str = external.to_str().expect("UTF-8 external path");
    let args = [
        "ref",
        "list",
        "-A",
        "-R",
        "all",
        "-b",
        vault.as_str(),
        "-r",
        external_str,
        "-f",
        "json",
    ];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let paths = ref_paths(&cold.stdout);
    assert_eq!(paths, vec!["papers/outside.md".to_string()]);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn membership_skips_assets_conflicts_and_hidden() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    harness.write(
        "ref/papers/note.assets/asset.md",
        "---\nid: asset\ntitle: Asset\nstatus: queued\n---\n# Asset\n",
    );
    harness.write(
        "ref/papers/real_note (conflict copy).md",
        "---\nid: conflict\ntitle: Conflict\nstatus: queued\n---\n# Conflict\n",
    );
    harness.write(
        "ref/.hidden/hidden.md",
        "---\nid: hidden\ntitle: Hidden\nstatus: queued\n---\n# Hidden\n",
    );
    age_all(&harness, &["ref/papers/alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    assert_eq!(
        ref_paths(&cold.stdout),
        vec!["ref/papers/alpha.md".to_string()]
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn schedule_crossing_midnight_recomputes_blocked_from_warm_facts() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    write_task(
        &harness,
        "mac_inbox.md",
        "- [?] #task #ref [[ref/papers/alpha]] [scheduled:: 2026-07-11] ^ref-alpha",
    );
    age_all(&harness, &["ref/papers/alpha.md", "mac_inbox.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let evening = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(evening.status.success());
    let evening_row = ref_row(&evening.stdout, "ref/papers/alpha.md");
    assert_eq!(evening_row["blocked"], true);
    let reasons = evening_row["blocked_by"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        reasons
            .iter()
            .any(|reason| reason["kind"] == "local_schedule"),
        "expected local_schedule: {reasons:?}"
    );

    let mut morning = harness.command(Path::new(BOB_BIN), &args, false);
    morning.env("BOB_NOW", "2026-07-12 09:00:00");
    let morning = morning.output().expect("morning run");
    assert!(morning.status.success());
    let morning_row = ref_row(&morning.stdout, "ref/papers/alpha.md");
    let morning_reasons = morning_row["blocked_by"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !morning_reasons
            .iter()
            .any(|reason| reason["kind"] == "local_schedule"),
        "schedule should clear after the date: {morning_reasons:?}"
    );
    let mut bypass = harness.command(Path::new(BOB_BIN), &args, true);
    bypass.env("BOB_NOW", "2026-07-12 09:00:00");
    let bypass = bypass.output().expect("morning bypass");
    assert_same_output(&morning, &bypass);
}

#[test]
fn create_delete_rename_and_corruption_fallback() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    age_all(&harness, &["ref/papers/alpha.md"]);
    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());

    harness.write(
        "ref/papers/beta.md",
        "---\nid: beta\ntitle: Beta Paper\nstatus: queued\n---\n\n# Beta Paper\n",
    );
    harness.age_file(&harness.vault().join("ref/papers/beta.md"));
    let created = harness.run(Path::new(BOB_BIN), &args, false);
    let created_paths = ref_paths(&created.stdout);
    assert!(created_paths.contains(&"ref/papers/beta.md".to_string()));
    let created_bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&created, &created_bypass);

    fs::rename(
        harness.vault().join("ref/papers/beta.md"),
        harness.vault().join("ref/papers/gamma.md"),
    )
    .expect("rename note");
    harness.age_file(&harness.vault().join("ref/papers/gamma.md"));
    let renamed = harness.run(Path::new(BOB_BIN), &args, false);
    let renamed_paths = ref_paths(&renamed.stdout);
    assert!(renamed_paths.contains(&"ref/papers/gamma.md".to_string()));
    assert!(!renamed_paths.contains(&"ref/papers/beta.md".to_string()));
    let renamed_bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&renamed, &renamed_bypass);

    fs::remove_file(harness.vault().join("ref/papers/gamma.md"))
        .expect("delete");
    let deleted = harness.run(Path::new(BOB_BIN), &args, false);
    assert_eq!(
        ref_paths(&deleted.stdout),
        vec!["ref/papers/alpha.md".to_string()]
    );
    let deleted_bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&deleted, &deleted_bypass);

    let cache = harness.cache_file(NOTE_NS);
    fs::write(&cache, b"corrupt JSON").expect("corrupt cache");
    let recovered = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(recovered.status.success());
    assert_same_output(&deleted, &recovered);
}

#[test]
fn two_vaults_stay_isolated() {
    let first = Harness::new();
    let second = Harness::new();
    write_alpha(&first, "");
    write_alpha(&second, "");
    first.write(
        "ref/papers/alpha.md",
        "---\nid: alpha\ntitle: First Vault\nstatus: queued\n---\n\n# First Vault\n",
    );
    second.write(
        "ref/papers/alpha.md",
        "---\nid: alpha\ntitle: Second Vault\nstatus: queued\n---\n\n# Second Vault\n",
    );
    age_all(&first, &["ref/papers/alpha.md"]);
    age_all(&second, &["ref/papers/alpha.md"]);

    let first_args = list_args(vault_str(&first));
    let second_args = list_args(vault_str(&second));
    let first_out = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_out = second.run(Path::new(BOB_BIN), &second_args, false);
    assert!(first_out.status.success());
    assert!(second_out.status.success());
    assert_ne!(first.cache_file(NOTE_NS), second.cache_file(NOTE_NS));
    poison_title(
        &first,
        &first.cache_file(NOTE_NS),
        "ref/papers/alpha.md",
        "POISONED CACHE SENTINEL",
    );
    let first_warm = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_warm = second.run(Path::new(BOB_BIN), &second_args, false);
    assert_eq!(
        ref_row(&first_warm.stdout, "ref/papers/alpha.md")["title"],
        "POISONED CACHE SENTINEL"
    );
    assert_eq!(
        ref_row(&second_warm.stdout, "ref/papers/alpha.md")["title"],
        "Second Vault"
    );
    assert_same_output(&second_out, &second_warm);
}

#[test]
fn concurrent_processes_leave_complete_envelopes() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    write_task(
        &harness,
        "mac_inbox.md",
        "- [ ] #task #ref [[ref/papers/alpha]] ^ref-alpha",
    );
    age_all(&harness, &["ref/papers/alpha.md", "mac_inbox.md"]);
    let vault = vault_str(&harness);
    let args = list_args(vault);
    let first = harness
        .command(Path::new(BOB_BIN), &args, false)
        .spawn()
        .expect("spawn first scan");
    let second = harness
        .command(Path::new(BOB_BIN), &args, false)
        .spawn()
        .expect("spawn second scan");
    let first = first.wait_with_output().expect("wait first");
    let second = second.wait_with_output().expect("wait second");
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_same_output(&first, &second);
    let note_envelope = harness.read_envelope(&harness.cache_file(NOTE_NS));
    assert_eq!(
        note_envelope["files"]["ref/papers/alpha.md"]["facts"]
            .as_array()
            .expect("note facts")
            .len(),
        1
    );
    let task_envelope = harness.read_envelope(&harness.cache_file(TASK_NS));
    assert_eq!(
        task_envelope["files"]["mac_inbox.md"]["facts"]
            .as_array()
            .expect("task facts")
            .len(),
        1
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&first, &bypass);
}

#[test]
fn git_dates_flag_still_runs_against_warm_facts() {
    let harness = Harness::new();
    write_alpha(&harness, "");
    age_all(&harness, &["ref/papers/alpha.md"]);
    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    let git_args = [
        "ref", "list", "-A", "-R", "all", "-g", "-b", vault, "-f", "json",
    ];
    let with_git = harness.run(Path::new(BOB_BIN), &git_args, false);
    assert!(
        with_git.status.success(),
        "{}",
        String::from_utf8_lossy(&with_git.stderr)
    );
    let doc: Value = serde_json::from_slice(&with_git.stdout).expect("json");
    assert!(
        doc["coverage"]["git_dates"].is_string()
            || doc["coverage"].get("git_dates").is_none()
    );
}
