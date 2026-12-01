use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn project_note(status: &str, extra_tasks: &str) -> String {
    format!(
        "---\nparent: \"[[dev]]\"\ntype: \"[[project]]\"\nstatus: {status}\n---\n\n# Alpha\n\n## Tasks\n\n- [ ] #task Ship Alpha #hide ^prj\n{extra_tasks}"
    )
}

fn write_area(harness: &Harness) {
    harness.write(
        "dev.md",
        "---\nparent: \"[[area]]\"\ntype: \"[[area]]\"\n---\n# Dev\n",
    );
}

fn write_alpha(harness: &Harness, extra_tasks: &str) {
    harness.write("Alpha.md", project_note("wip", extra_tasks));
}

fn age_all(harness: &Harness, names: &[&str]) {
    for name in names {
        harness.age_file(&harness.vault().join(name));
    }
}

fn vault_str(harness: &Harness) -> &str {
    harness.vault().to_str().expect("UTF-8 test vault path")
}

fn list_args<'a>(vault: &'a str) -> [&'a str; 6] {
    ["projects", "list", "-b", vault, "-f", "json"]
}

fn shown_count(stdout: &[u8], path: &str) -> u64 {
    let value: Value = serde_json::from_slice(stdout).expect("projects JSON");
    value["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .find(|project| project["path"] == path)
        .unwrap_or_else(|| panic!("missing project {path}"))["tasks"]["shown"]
        .as_u64()
        .expect("shown count")
}

fn project_status(stdout: &[u8], path: &str) -> String {
    let value: Value = serde_json::from_slice(stdout).expect("projects JSON");
    value["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .find(|project| project["path"] == path)
        .unwrap_or_else(|| panic!("missing project {path}"))["status"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn project_parent(stdout: &[u8], path: &str) -> Option<String> {
    let value: Value = serde_json::from_slice(stdout).expect("projects JSON");
    value["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .find(|project| project["path"] == path)
        .unwrap_or_else(|| panic!("missing project {path}"))["parent"]
        .as_str()
        .map(str::to_string)
}

fn project_paths(stdout: &[u8]) -> Vec<String> {
    let value: Value = serde_json::from_slice(stdout).expect("projects JSON");
    value["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .filter_map(|project| project["path"].as_str().map(str::to_string))
        .collect()
}

fn poison_status(harness: &Harness, cache: &Path, sentinel: &str) {
    let mut envelope = harness.read_envelope(cache);
    envelope["files"]["Alpha.md"]["facts"][0]["project"]["status"] =
        serde_json::json!({"Other": sentinel});
    fs::write(cache, serde_json::to_vec(&envelope).unwrap())
        .expect("write poisoned cache");
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(&harness, "- [ ] #task shown helper\n");
    age_all(&harness, &["dev.md", "Alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(project_status(&cold.stdout, "Alpha.md"), "wip");

    let cache = harness.cache_file("project-facts");
    assert!(cache.exists(), "project-facts cache was written");
    harness.poison_fact(
        &cache,
        "Alpha.md",
        0,
        "contents",
        "POISONED CACHE BODY",
    );
    poison_status(&harness, &cache, "POISONED CACHE SENTINEL");
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        project_status(&warm.stdout, "Alpha.md"),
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
fn copied_binary_rejects_facts_from_the_original_build() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(&harness, "- [ ] #task shown helper\n");
    age_all(&harness, &["dev.md", "Alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(first.status.success());
    let cache = harness.cache_file("project-facts");
    let first_build =
        harness.read_envelope(&cache)["build"]["executable"].clone();
    poison_status(&harness, &cache, "POISONED CACHE SENTINEL");

    let copied_binary = harness.copy_binary(Path::new(BOB_BIN), "bob-copy");
    let rebuilt = harness.run(&copied_binary, &args, false);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&first, &rebuilt);

    let rebuilt_envelope = harness.read_envelope(&cache);
    assert_ne!(rebuilt_envelope["build"]["executable"], first_build);
    assert_eq!(
        rebuilt_envelope["build"]["executable"],
        serde_json::Value::String(copied_binary.to_string_lossy().into_owned())
    );
    assert!(
        !rebuilt_envelope
            .to_string()
            .contains("POISONED CACHE SENTINEL"),
        "copied binary rebuilt instead of reusing poisoned facts"
    );
}

#[test]
fn schedule_crossing_midnight_recomputes_shown_from_warm_facts() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(
        &harness,
        "- [ ] #task tomorrow helper [scheduled::2026-07-11]\n",
    );
    age_all(&harness, &["dev.md", "Alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let evening = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(evening.status.success());
    assert_eq!(shown_count(&evening.stdout, "Alpha.md"), 0);

    let cache = harness.cache_file("project-facts");
    let before = fs::read(&cache).expect("warm cache");
    let mut morning = harness.command(Path::new(BOB_BIN), &args, false);
    morning.env("BOB_NOW", "2026-07-11 00:00:01");
    let morning = morning.output().expect("run after midnight");
    assert!(
        morning.status.success(),
        "{}",
        String::from_utf8_lossy(&morning.stderr)
    );
    assert_eq!(shown_count(&morning.stdout, "Alpha.md"), 1);
    assert_eq!(
        fs::read(&cache).expect("cache after clock change"),
        before,
        "unchanged facts must not rewrite the envelope"
    );

    let mut bypass = harness.command(Path::new(BOB_BIN), &args, true);
    bypass.env("BOB_NOW", "2026-07-11 00:00:01");
    let bypass = bypass.output().expect("bypass after midnight");
    assert_same_output(&morning, &bypass);
}

#[test]
fn only_parent_edits_rehydrate_unchanged_child_facts() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(&harness, "- [ ] #task shown helper\n");
    age_all(&harness, &["dev.md", "Alpha.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert_eq!(
        project_parent(&cold.stdout, "Alpha.md").as_deref(),
        Some("dev.md")
    );

    harness.write("dev.md", "# Untyped host\n");
    harness.age_file(&harness.vault().join("dev.md"));
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_eq!(
        project_parent(&warm.stdout, "Alpha.md"),
        None,
        "unchanged Alpha.md must drop its parent once dev.md is untyped"
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn archived_and_uppercase_notes_stay_excluded() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(&harness, "- [ ] #task shown helper\n");
    harness.write(
        "done/Archived.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task hidden #hide ^prj\n",
    );
    harness.write(
        "_templates/Template.md",
        "---\ntype: [[project]]\n---\n- [ ] #task hidden #hide ^prj\n",
    );
    harness.write(
        "Upper.MD",
        "---\ntype: [[project]]\n---\n- [ ] #task hidden #hide ^prj\n",
    );
    age_all(
        &harness,
        &[
            "dev.md",
            "Alpha.md",
            "done/Archived.md",
            "_templates/Template.md",
            "Upper.MD",
        ],
    );

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    let paths = project_paths(&cold.stdout);
    assert_eq!(paths, vec!["Alpha.md".to_string()]);
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn terminal_status_survives_warm_hits() {
    let harness = Harness::new();
    write_area(&harness);
    harness.write("Done.md", project_note("done", "- [x] #task leftover\n"));
    harness.write(
        "Canceled.md",
        project_note("canceled", "- [-] #task leftover\n"),
    );
    age_all(&harness, &["dev.md", "Done.md", "Canceled.md"]);

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert_eq!(project_status(&cold.stdout, "Done.md"), "done");
    assert_eq!(project_status(&cold.stdout, "Canceled.md"), "canceled");
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn two_vaults_stay_isolated() {
    let first = Harness::new();
    let second = Harness::new();
    write_area(&first);
    write_alpha(&first, "- [ ] #task first vault\n");
    write_area(&second);
    write_alpha(&second, "- [ ] #task second vault\n");
    age_all(&first, &["dev.md", "Alpha.md"]);
    age_all(&second, &["dev.md", "Alpha.md"]);

    let first_args = list_args(vault_str(&first));
    let second_args = list_args(vault_str(&second));
    let first_out = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_out = second.run(Path::new(BOB_BIN), &second_args, false);
    assert!(first_out.status.success());
    assert!(second_out.status.success());
    let first_cache = first.cache_file("project-facts");
    let second_cache = second.cache_file("project-facts");
    assert_ne!(first_cache, second_cache);
    poison_status(&first, &first_cache, "POISONED CACHE SENTINEL");
    let first_warm = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_warm = second.run(Path::new(BOB_BIN), &second_args, false);
    assert_eq!(
        project_status(&first_warm.stdout, "Alpha.md"),
        "POISONED CACHE SENTINEL"
    );
    assert_eq!(project_status(&second_warm.stdout, "Alpha.md"), "wip");
    assert_same_output(&second_out, &second_warm);
}

#[test]
fn concurrent_processes_leave_a_complete_project_envelope() {
    let harness = Harness::new();
    write_area(&harness);
    let mut extra = String::new();
    for index in 0..80 {
        extra.push_str(&format!("- [ ] #task helper {index}\n"));
    }
    write_alpha(&harness, &extra);
    age_all(&harness, &["dev.md", "Alpha.md"]);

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
    let first = first.wait_with_output().expect("wait for first scan");
    let second = second.wait_with_output().expect("wait for second scan");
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

    let envelope = harness.read_envelope(&harness.cache_file("project-facts"));
    assert_eq!(
        envelope["files"]["Alpha.md"]["facts"]
            .as_array()
            .expect("cached facts")
            .len(),
        1
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&first, &bypass);
}

#[test]
fn invalid_utf8_notes_match_across_cache_modes() {
    let harness = Harness::new();
    write_area(&harness);
    write_alpha(&harness, "- [ ] #task shown helper\n");
    age_all(&harness, &["dev.md", "Alpha.md"]);
    harness.write("bad.md", b"---\ntype: \"[[project]]\"\n---\n\xff\xfe\n");

    let vault = vault_str(&harness);
    let args = list_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        String::from_utf8_lossy(&cold.stderr).contains("bad.md")
            || String::from_utf8_lossy(&cold.stdout).contains("bad.md"),
        "invalid bytes must surface: stdout={} stderr={}",
        String::from_utf8_lossy(&cold.stdout),
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}
