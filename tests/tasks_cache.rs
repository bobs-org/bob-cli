use std::{fs, path::Path, time::SystemTime};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn query_args(harness: &Harness) -> [&str; 7] {
    [
        "query",
        "--bob-dir",
        harness.vault().to_str().expect("UTF-8 test vault path"),
        "--format",
        "json",
        "--tasks",
        "",
    ]
}

fn create_one_task(harness: &Harness) {
    let note = harness.write(
        "Tasks.md",
        "- [ ] #task Keep the cache honest 📅 2026-07-11 🆔 prerequisite\n",
    );
    harness.age_file(&note);
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    create_one_task(&harness);
    let args = query_args(&harness);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cold_json: Value =
        serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert!(cold_json.to_string().contains("Keep the cache honest"));

    let cache = harness.cache_file("tasks");
    harness.poison_fact(
        &cache,
        "Tasks.md",
        0,
        "description",
        "POISONED CACHE SENTINEL",
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let warm_json: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert!(warm_json.to_string().contains("POISONED CACHE SENTINEL"));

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
    create_one_task(&harness);
    let args = query_args(&harness);
    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let cache = harness.cache_file("tasks");
    let first_build =
        harness.read_envelope(&cache)["build"]["executable"].clone();
    harness.poison_fact(
        &cache,
        "Tasks.md",
        0,
        "description",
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
        copied_binary.to_string_lossy().as_ref()
    );
    assert!(!rebuilt_envelope
        .to_string()
        .contains("POISONED CACHE SENTINEL"));
    let bypass = harness.run(&copied_binary, &args, true);
    assert_same_output(&rebuilt, &bypass);
}

#[test]
fn concurrent_processes_leave_a_complete_cache_envelope() {
    let harness = Harness::new();
    let mut contents = String::new();
    for index in 0..500 {
        contents.push_str(&format!(
            "- [ ] #task concurrent item {index} 🆔 task-{index}\n"
        ));
    }
    let note = harness.write("Tasks.md", contents);
    fs::OpenOptions::new()
        .write(true)
        .open(&note)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(
            SystemTime::now() - std::time::Duration::from_secs(10),
        ))
        .unwrap();
    let args = query_args(&harness);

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

    let envelope = harness.read_envelope(&harness.cache_file("tasks"));
    assert_eq!(
        envelope["files"]["Tasks.md"]["facts"]
            .as_array()
            .unwrap()
            .len(),
        500
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&first, &bypass);
}
