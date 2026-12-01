use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn write_area(harness: &Harness) {
    harness.write(
        "dev.md",
        "---\nparent: \"[[area]]\"\ntype: \"[[area]]\"\n---\n# Dev\n## Tasks\n\n- [ ] #task Keep going\n",
    );
}

fn write_notebook(harness: &Harness, summary: &str) {
    harness.write(
        "dev_tools.md",
        format!(
            "---\nparent: \"[[dev]]\"\ntemplate: \"[[new_notebook]]\"\ntype: \"[[notebook]]\"\nsummary: {summary}\ncreated: 2026-11-09T09:14:00-05:00\n---\n\n# Developer tools\n\n- A note [created::2026-11-09]\n"
        ),
    );
}

fn age_all(harness: &Harness, names: &[&str]) {
    for name in names {
        let path = harness.vault().join(name);
        harness.age_file(&path);
    }
}

fn notebook_summary(stdout: &[u8], path: &str) -> String {
    let value: Value = serde_json::from_slice(stdout).expect("notebooks JSON");
    value["notebooks"]
        .as_array()
        .expect("notebooks array")
        .iter()
        .find(|note| note["path"] == path)
        .unwrap_or_else(|| panic!("missing notebook {path}"))
        .get("summary")
        .cloned()
        .unwrap_or(Value::Null)
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn notebook_issue_codes(stdout: &[u8], path: &str) -> Vec<String> {
    let value: Value = serde_json::from_slice(stdout).expect("notebooks JSON");
    let notebooks = value
        .get("notebooks")
        .and_then(|notes| notes.as_array())
        .cloned()
        .unwrap_or_default();
    notebooks
        .iter()
        .find(|note| note["path"] == path)
        .map(|note| {
            note["issues"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|issue| issue["code"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn vault_str(harness: &Harness) -> &str {
    harness.vault().to_str().expect("UTF-8 test vault path")
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Command-line tools.");
    age_all(&harness, &["dev.md", "dev_tools.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "list", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(
        notebook_summary(&cold.stdout, "dev_tools.md"),
        "Command-line tools."
    );

    let cache = harness.cache_file("snapshot-facts");
    assert!(cache.exists(), "snapshot-facts cache was written");
    harness.poison_fact(
        &cache,
        "dev_tools.md",
        0,
        "summary_raw",
        "POISONED CACHE SENTINEL",
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        notebook_summary(&warm.stdout, "dev_tools.md"),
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
    write_notebook(&harness, "Command-line tools.");
    age_all(&harness, &["dev.md", "dev_tools.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "list", "-b", vault, "-f", "json"];
    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(first.status.success());
    let cache = harness.cache_file("snapshot-facts");
    let first_build =
        harness.read_envelope(&cache)["build"]["executable"].clone();
    harness.poison_fact(
        &cache,
        "dev_tools.md",
        0,
        "summary_raw",
        "POISONED CACHE SENTINEL",
    );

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
fn album_only_change_reclassifies_unchanged_record_notes() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Tools.");
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nrecord: {noun: eat}\n---\n# Eat\n",
    );
    harness.write(
        "rec.md",
        "---\ntype: [[eat]]\nparent: \"[[dev_tools]]\"\n---\nbody\n",
    );
    age_all(&harness, &["dev.md", "dev_tools.md", "eat.md", "rec.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "check", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        notebook_issue_codes(&cold.stdout, "dev_tools.md")
            .contains(&"notebook_child_kind".to_string()),
        "record names the notebook while eat is the album noun: {}",
        String::from_utf8_lossy(&cold.stderr)
    );

    // Change only the album noun; rec.md stays byte-identical and cached.
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nrecord: {noun: drink}\n---\n# Eat\n",
    );
    harness.age_file(&harness.vault().join("eat.md"));

    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        !notebook_issue_codes(&warm.stdout, "dev_tools.md")
            .contains(&"notebook_child_kind".to_string()),
        "unchanged rec.md reclassified once eat stopped being a noun: {}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn deletion_of_album_reclassifies_unchanged_records() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Tools.");
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nrecord: {noun: eat}\n---\n# Eat\n",
    );
    harness.write(
        "rec.md",
        "---\ntype: [[eat]]\nparent: \"[[dev_tools]]\"\n---\nbody\n",
    );
    age_all(&harness, &["dev.md", "dev_tools.md", "eat.md", "rec.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "check", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        notebook_issue_codes(&cold.stdout, "dev_tools.md")
            .contains(&"notebook_child_kind".to_string()),
        "setup must report the child-kind offender: {}",
        String::from_utf8_lossy(&cold.stderr)
    );

    fs::remove_file(harness.vault().join("eat.md")).unwrap();
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        !notebook_issue_codes(&warm.stdout, "dev_tools.md")
            .contains(&"notebook_child_kind".to_string()),
        "deleting the album drops the noun claim for unchanged rec.md: {}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn props_show_cold_warm_and_bypass_agree() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Command-line tools.");
    harness.write(
        "proj.md",
        "---\nparent: \"[[dev]]\"\ntype: \"[[project]]\"\nstatus: wip\n---\n\n# Proj\n\n## Tasks\n\n- [ ] #task Keep going\n",
    );
    age_all(&harness, &["dev.md", "dev_tools.md", "proj.md"]);

    let vault = vault_str(&harness);
    let args = ["props", "show", "-b", vault, "-f", "json", "proj.md"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);

    let value: Value =
        serde_json::from_slice(&cold.stdout).expect("props JSON");
    assert_eq!(value["note_kind"], "project");
    assert!(
        value.get("contract").is_some(),
        "project notes report the snapshot-backed contract"
    );
}

#[test]
fn invalid_utf8_notes_stay_partial_across_cache_modes() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Command-line tools.");
    age_all(&harness, &["dev.md", "dev_tools.md"]);
    harness.write(
        "bad.md",
        b"---\ntype: \"[[notebook]]\"\nparent: \"[[dev]]\"\n---\n\xff\xfe invalid\n",
    );

    let vault = vault_str(&harness);
    let args = ["notebooks", "list", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        String::from_utf8_lossy(&cold.stderr).contains("bad.md"),
        "invalid bytes surface as a partial-snapshot diagnostic: {}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn malformed_album_schema_keeps_the_noun_claim_warm() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Tools.");
    // Invalid `title: {}` field keeps the noun claim for discovery.
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nrecord: {noun: eat, fields: {title: {}}}\n---\n# Eat\n",
    );
    harness.write(
        "rec.md",
        "---\ntype: [[eat]]\nparent: \"[[dev_tools]]\"\n---\nbody\n",
    );
    age_all(&harness, &["dev.md", "dev_tools.md", "eat.md", "rec.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "check", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        notebook_issue_codes(&cold.stdout, "dev_tools.md")
            .contains(&"notebook_child_kind".to_string()),
        "malformed schema still preserves the noun claim: {}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn body_retention_transitions_follow_type_edits() {
    let harness = Harness::new();
    write_area(&harness);
    write_notebook(&harness, "Tools.");
    age_all(&harness, &["dev.md", "dev_tools.md"]);

    let vault = vault_str(&harness);
    let args = ["notebooks", "list", "-b", vault, "-f", "json"];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert_eq!(notebook_summary(&cold.stdout, "dev_tools.md"), "Tools.");

    // Retitle and drop the notebook type: the note becomes unretained and
    // leaves the catalog without rereading any other file.
    harness.write("dev_tools.md", "# Just a note\n");
    harness.age_file(&harness.vault().join("dev_tools.md"));

    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        !String::from_utf8_lossy(&warm.stdout).contains("dev_tools.md"),
        "untyped notes leave the notebook catalog: {}",
        String::from_utf8_lossy(&warm.stdout)
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn concurrent_processes_leave_a_complete_snapshot_envelope() {
    let harness = Harness::new();
    write_area(&harness);
    let mut body = String::from(
        "---\nparent: \"[[dev]]\"\ntemplate: \"[[new_notebook]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\ncreated: 2026-11-09T09:14:00-05:00\n---\n\n# Tools\n",
    );
    for index in 0..200 {
        body.push_str(&format!("- Note {index} [created::2026-11-09]\n"));
    }
    harness.write("dev_tools.md", body);
    harness.age_file(&harness.vault().join("dev_tools.md"));
    harness.age_file(&harness.vault().join("dev.md"));

    let vault = vault_str(&harness);
    let args = ["notebooks", "list", "-b", vault, "-f", "json"];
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

    let envelope = harness.read_envelope(&harness.cache_file("snapshot-facts"));
    assert_eq!(
        envelope["files"]["dev_tools.md"]["facts"]
            .as_array()
            .expect("cached facts")
            .len(),
        1
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&first, &bypass);
}
