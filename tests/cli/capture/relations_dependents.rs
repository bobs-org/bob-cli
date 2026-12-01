//! Capture moving-close composition (`docs/task-relations.md` MD8):
//! label-policy moves land before cancel/complete recovery.
//!
//! Dry-run and real-run JSON must agree except for bob-authored
//! would-forms.

use crate::support::*;
use std::fs;
use std::path::Path;

const NOW: &str = "2026-10-14 10:20:00";
const DAY: &str = "## Pomodoros\n- [ ] Unrelated placeholder\n";

const CONFIG: &str = concat!(
    "relations:\n",
    "  cancel_labels:\n",
    "    - duplicate of\n",
    "    - {label: superseded by, dependents: move}\n",
    "  complete_labels:\n",
    "    - implemented by\n",
    "    - {label: verified by, dependents: move}\n",
);

fn setup(
    name: &str,
) -> (
    TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_blocked_tasks_settings(&vault);
    let day = vault.join("day.md");
    write_file(&day, DAY);
    let config = vault.join("config.yml");
    write_file(&config, CONFIG);
    (temp, vault, day, config)
}

fn read(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative)).expect("read note")
}

fn snapshot(vault: &Path, relatives: &[&str]) -> Vec<(String, String)> {
    relatives
        .iter()
        .map(|relative| ((*relative).to_string(), read(vault, relative)))
        .collect()
}

fn assert_unchanged(vault: &Path, before: &[(String, String)]) {
    for (relative, contents) in before {
        assert_eq!(
            read(vault, relative),
            *contents,
            "{relative} must stay byte-identical"
        );
    }
}

fn capture_json(
    vault: &Path,
    day: &Path,
    config: &Path,
    draft: &str,
) -> serde_json::Value {
    capture_json_with(vault, day, config, draft, &[])
}

fn capture_json_with(
    vault: &Path,
    day: &Path,
    config: &Path,
    draft: &str,
    extra: &[&str],
) -> serde_json::Value {
    let run = |dry_run: bool| {
        let mut command = bob_command();
        command
            .arg("capture")
            .arg("-b")
            .arg(vault)
            .arg("-f")
            .arg("json");
        command.args(extra);
        if dry_run {
            command.arg("--dry-run");
        }
        command.arg("--").arg(draft);
        command
            .env("BOB_DAY_FILE", day)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", config);
        let output = command.output().expect("run capture");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    };
    let dry: serde_json::Value = run(true);
    assert_eq!(dry["dry_run"], true);
    let real: serde_json::Value = run(false);
    assert_eq!(real["dry_run"], false);
    let mut masked = dry.clone();
    masked["dry_run"] = serde_json::Value::Bool(false);
    if let Some(serde_json::Value::Array(items)) = masked.get_mut("captures") {
        for item in items {
            item["dry_run"] = serde_json::Value::Bool(false);
        }
    }
    let masked_text = serde_json::to_string(&masked).expect("dry JSON");
    let masked_text = masked_text
        .replace("would cancel", "cancelled")
        .replace("would remove", "removed")
        .replace("would unblock", "unblocked")
        .replace("would complete", "completed")
        .replace("would strike", "struck")
        .replace("would move", "moved")
        .replace("would wait", "now waits");
    let masked: serde_json::Value =
        serde_json::from_str(&masked_text).expect("normalized dry JSON");
    assert_eq!(
        masked, real,
        "dry-run JSON must equal real-run JSON except for would-forms"
    );
    real
}

fn capture_fail_code(
    vault: &Path,
    day: &Path,
    config: &Path,
    draft: &str,
) -> (String, String) {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft);
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .env("BOB_CONFIG_FILE", config);
    let output = command.output().expect("run bob capture");
    assert!(!output.status.success(), "refusal must fail");
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("error JSON");
    (
        value["code"].as_str().unwrap_or_default().to_string(),
        value["error"].as_str().unwrap_or_default().to_string(),
    )
}

fn work_note() -> &'static str {
    concat!(
        "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
        "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
        "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
        "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
        "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
    )
}

#[test]
fn moving_cancel_repoints_dependent_before_close() {
    let (_temp, vault, day, config) = setup("bob-cli-move-cancel");
    write_file(&vault.join("work.md"), work_note());

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    let cancel = &json["relation_cancels"][0];
    assert!(cancel.get("dependents").is_some(), "{cancel}");
    let deps = &cancel["dependents"];
    assert_eq!(deps["target_verdict"], "accepts", "{deps}");
    assert_eq!(deps["moved"].as_array().unwrap().len(), 1, "{deps}");
    assert_eq!(deps["moved"][0]["path"], "work.md");
    assert_eq!(deps["moved"][0]["block_id"], "load-test");
    assert_eq!(deps["moved"][0]["text"], "Load test REST");
    assert_eq!(deps["moved"][0]["target"]["path"], "work.md");
    assert_eq!(deps["moved"][0]["target"]["block_id"], "graphql");
    assert_eq!(deps["moved"][0]["target"]["text"], "GraphQL API");
    assert!(deps["moved"][0].get("minted_block_id").is_none(), "{deps}");
    assert_eq!(
        deps["moved"][0]["message"],
        "⛓ “Load test REST” now waits on “GraphQL API”",
        "{deps}"
    );
    assert_eq!(deps["stayed"].as_array().unwrap().len(), 0, "{deps}");
    assert_eq!(
        deps["message"], "· moved 1 dependent to “GraphQL API”",
        "{deps}"
    );
    assert!(
        cancel["message"]
            .as_str()
            .unwrap_or_default()
            .ends_with("· moved 1 dependent to “GraphQL API”"),
        "{cancel}"
    );
    assert!(
        cancel["recovered"]
            .as_array()
            .is_none_or(|rows| rows.is_empty()),
        "moved D is absent from recovery: {cancel}"
    );

    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [-] #task Ship v1 via REST"),
        "S cancels:\n{work}"
    );
    assert!(
        work.contains("🧱 **MOVED:**"),
        "S records the move:\n{work}"
    );
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^graphql]]"),
        "D waits on T:\n{work}"
    );
    assert!(
        work.contains("- [?] #task Load test REST"),
        "D stays blocked:\n{work}"
    );
    assert!(
        !work.contains("[unblocked::"),
        "moved D has no unblocked stamp:\n{work}"
    );
}

#[test]
fn moving_complete_repoints_dependent_before_close() {
    let (_temp, vault, day, config) = setup("bob-cli-move-complete");
    write_file(&vault.join("work.md"), work_note());

    let json = capture_json_with(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"verified by\"",
        &["-p", "none"],
    );
    let complete = &json["relation_completes"][0];
    let deps = &complete["dependents"];
    assert_eq!(deps["target_verdict"], "accepts", "{deps}");
    assert_eq!(deps["moved"][0]["block_id"], "load-test", "{deps}");
    assert_eq!(
        deps["message"], "· moved 1 dependent to “GraphQL API”",
        "{deps}"
    );
    let unblocked = complete["task_complete"]["unblocked"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        unblocked.iter().all(|row| row["block_id"] != "load-test"),
        "moved D is absent from offers: {complete}"
    );

    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [x] #task Ship v1 via REST"),
        "S completes:\n{work}"
    );
    assert!(
        work.contains("- [?] #task Load test REST")
            && work.contains("[[#^graphql]]")
            && !work.contains("[unblocked::"),
        "D stays blocked on T:\n{work}"
    );
}

#[test]
fn reverse_new_target_receives_the_dependent() {
    let (_temp, vault, day, config) = setup("bob-cli-move-new-target");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "GraphQL API ~~work:rest|\"superseded by\"",
    );
    let minted = json["minted_relation_block_ids"][0]["block_id"]
        .as_str()
        .expect("~~ mints the new task id")
        .to_string();
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"][0]["block_id"], "load-test", "{deps}");
    assert_eq!(deps["moved"][0]["target"]["block_id"], minted, "{deps}");

    let work = read(&vault, "work.md");
    assert!(
        work.contains(&format!("[[mac_inbox#^{minted}]]"))
            && work.contains("- [?] #task Load test REST"),
        "D waits on the new target:\n{work}"
    );
}

#[test]
fn fan_out_attributes_each_target() {
    let (_temp, vault, day, config) = setup("bob-cli-move-fanout");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task gRPC API [id:: grpc] ^grpc\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\" ~work:grpc|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 2, "{deps}");
    assert_eq!(
        deps["message"],
        "· moved 1 dependent to “GraphQL API” · moved 1 dependent to “gRPC API”",
        "{deps}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("[[#^graphql]]") && work.contains("[[#^grpc]]"),
        "D waits on both targets:\n{work}"
    );
}

#[test]
fn two_sources_sharing_a_dependent_and_target() {
    let (_temp, vault, day, config) = setup("bob-cli-move-shared");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Ship SOAP [id:: soap] ^soap\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest, soap] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]], [[#^soap]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"\n\n@work+soap ~work:graphql|\"superseded by\"",
    );
    let captures = json["captures"].as_array().unwrap();
    assert_eq!(captures.len(), 2, "{json}");
    assert_eq!(
        captures[0]["relation_cancels"][0]["dependents"]["moved"][0]
            ["block_id"],
        "load-test",
        "{json}"
    );
    assert_eq!(
        captures[1]["relation_cancels"][0]["dependents"]["moved"][0]
            ["block_id"],
        "load-test",
        "{json}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^graphql]]")
            && work.contains("- [?] #task Load test REST"),
        "shared D waits on T once:\n{work}"
    );
}

#[test]
fn mixed_free_and_moving_labels_move_only_the_moving_target() {
    let (_temp, vault, day, config) = setup("bob-cli-move-mixed");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Other dest [id:: other] ^other\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:other|\"duplicate of\" ~work:graphql|\"superseded by\"",
    );
    let cancel = &json["relation_cancels"][0];
    assert_eq!(
        cancel["labels"],
        serde_json::json!(["duplicate of", "superseded by"]),
        "{cancel}"
    );
    let deps = &cancel["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 1, "{deps}");
    assert_eq!(deps["moved"][0]["target"]["block_id"], "graphql", "{deps}");
    assert_eq!(
        deps["message"], "· moved 1 dependent to “GraphQL API”",
        "{deps}"
    );
}

#[test]
fn already_closed_source_moves_nothing() {
    let (_temp, vault, day, config) = setup("bob-cli-move-closed");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [-] #task Ship v1 via REST [id:: rest] [cancelled:: 2026-10-01] ^rest\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    );
    let before = snapshot(&vault, &["work.md"]);

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    assert!(
        json.get("relation_cancels").is_none(),
        "already-closed rows stay out of JSON: {json}"
    );
    assert_eq!(
        json["relation_updates"][0]["cancel_effect"], "already_closed",
        "{json}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^rest]]"),
        "D is untouched:\n{work}"
    );
    assert!(!work.contains("**MOVED:**"), "no MOVED line:\n{work}");
    assert_eq!(
        work.matches("- [-] #task Ship v1 via REST").count(),
        1,
        "S stays cancelled:\n{work}"
    );
    let _ = before;
}

#[test]
fn unchanged_readd_moves_nothing() {
    let (_temp, vault, day, config) = setup("bob-cli-move-unchanged");
    write_file(&vault.join("work.md"), work_note());

    let first = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    assert!(first["relation_cancels"][0].get("dependents").is_some());
    let after_first = snapshot(&vault, &["work.md", "day.md"]);

    let second = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    assert_eq!(second["relation_updates"][0]["action"], "unchanged");
    assert!(second.get("relation_cancels").is_none(), "{second}");
    assert_unchanged(&vault, &after_first);
}

#[test]
fn relabel_into_moving_label_moves_dependents() {
    let (_temp, vault, day, config) = setup("bob-cli-move-relabel");
    write_file(&vault.join("work.md"), work_note());

    let plain =
        capture_json(&vault, &day, &config, "@work+rest ~work:graphql|see");
    assert!(plain.get("relation_cancels").is_none(), "{plain}");
    assert!(read(&vault, "work.md").contains("- [ ] #task Ship v1 via REST"));

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    assert_eq!(json["relation_updates"][0]["action"], "relabeled");
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"][0]["block_id"], "load-test", "{deps}");
    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [-] #task Ship v1 via REST")
            && work.contains("[[#^graphql]]"),
        "relabel into moving cancels and moves:\n{work}"
    );
}

#[test]
fn opposite_effect_refusal_writes_nothing() {
    let (_temp, vault, day, config) = setup("bob-cli-move-conflict");
    write_file(&vault.join("work.md"), work_note());
    write_file(
        &vault.join("other.md"),
        "- [ ] #task Other dest [id:: other] ^other\n",
    );
    let before = snapshot(&vault, &["work.md", "other.md", "day.md"]);

    let (code, message) = capture_fail_code(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\" ~other:other|\"implemented by\"",
    );
    assert_eq!(code, "relation_close_effects_conflict");
    assert!(
        message.contains("can't be both cancelled and completed"),
        "{message}"
    );
    assert_unchanged(&vault, &before);
}

#[test]
fn free_close_omits_dependents_payload() {
    let (_temp, vault, day, config) = setup("bob-cli-move-free");
    write_file(&vault.join("work.md"), work_note());

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"duplicate of\"",
    );
    let cancel = &json["relation_cancels"][0];
    assert!(
        cancel.get("dependents").is_none(),
        "free closes omit dependents: {cancel}"
    );
    assert!(
        !cancel["message"]
            .as_str()
            .unwrap_or_default()
            .contains("moved"),
        "free-close copy stays byte-identical: {cancel}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [ ] #task Load test REST")
            && !work.contains("**MOVED:**"),
        "free close recovers D and writes no MOVED line:\n{work}"
    );
}

#[test]
fn zero_movers_still_publish_dependents() {
    let (_temp, vault, day, config) = setup("bob-cli-move-zero");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["target_verdict"], "accepts", "{deps}");
    assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{deps}");
    assert_eq!(deps["stayed"].as_array().unwrap().len(), 0, "{deps}");
    assert_eq!(deps["message"], "", "{deps}");
}

fn capture_human(
    vault: &Path,
    day: &Path,
    config: &Path,
    draft: &str,
    dry_run: bool,
) -> std::process::Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    command.arg("--").arg(draft);
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1");
    command.output().expect("run bob capture human")
}

fn task_block_for(
    json: &serde_json::Value,
    block_id: &str,
) -> Option<serde_json::Value> {
    json["task_blocks"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .find(|block| block["block_id"] == block_id)
        .cloned()
}

#[test]
fn present_cancel_human_renders_moved_once() {
    let (_temp, vault, day, config) = setup("bob-cli-present-cancel-human");
    write_file(&vault.join("work.md"), work_note());

    for dry in [true, false] {
        // Reset the vault for the real run so dry and real see the same input.
        write_file(&vault.join("work.md"), work_note());
        let output = capture_human(
            &vault,
            &day,
            &config,
            "@work+rest ~work:graphql|\"superseded by\"",
            dry,
        );
        assert_success(&output);
        let text = stdout(&output);
        let expected = if dry {
            "⛓ “Load test REST” would wait on “GraphQL API”"
        } else {
            "⛓ “Load test REST” now waits on “GraphQL API”"
        };
        assert_eq!(
            text.matches(expected).count(),
            1,
            "moved row renders once (dry={dry}):\n{text}"
        );
        assert!(
            !text.contains("freed") && !text.contains("unblocked"),
            "moved human never promises freed/unblocked (dry={dry}):\n{text}"
        );
    }
}

#[test]
fn present_complete_human_renders_moved_once() {
    let (_temp, vault, day, config) = setup("bob-cli-present-complete-human");
    write_file(&vault.join("work.md"), work_note());

    for dry in [true, false] {
        write_file(&vault.join("work.md"), work_note());
        let mut command = bob_command();
        command.arg("capture").arg("-b").arg(&vault);
        if dry {
            command.arg("--dry-run");
        }
        command.arg("-p").arg("none");
        command
            .arg("--")
            .arg("@work+rest ~work:graphql|\"verified by\"");
        command
            .env("BOB_NOW", NOW)
            .env("BOB_DAY_FILE", &day)
            .env("BOB_CONFIG_FILE", &config)
            .env("NO_COLOR", "1");
        let output = command.output().expect("run bob capture human");
        assert_success(&output);
        let text = stdout(&output);
        let expected = if dry {
            "⛓ “Load test REST” would wait on “GraphQL API”"
        } else {
            "⛓ “Load test REST” now waits on “GraphQL API”"
        };
        assert_eq!(
            text.matches(expected).count(),
            1,
            "complete moved row renders once (dry={dry}):\n{text}"
        );
    }
}

#[test]
fn present_malformed_stay_warns_once_in_json_only() {
    let (_temp, vault, day, config) = setup("bob-cli-present-malformed-human");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] until Friday\n",
        ),
    );

    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg("@work+rest ~work:graphql|\"superseded by\"");
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", &day)
        .env("BOB_CONFIG_FILE", &config);
    let output = command.output().expect("run capture json");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    let warnings = json["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|warning|
            warning["code"] == "relation_dependent_not_moved"
                && warning["message"]
                    == "⚠ “Load test REST” not moved · its DEPENDS ON line is malformed"
        ),
        "structured warning stays JSON-only: {warnings:?}"
    );

    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] until Friday\n",
        ),
    );
    let human = capture_human(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
        true,
    );
    assert_success(&human);
    let text = stdout(&human);
    assert_eq!(
        text.matches("not moved · its DEPENDS ON line is malformed")
            .count(),
        1,
        "stayed warning renders once in human:\n{text}"
    );
    assert!(
        !stderr(&human).contains("relation_dependent_not_moved"),
        "matching warning stays JSON-only:\n{}",
        stderr(&human)
    );
}

#[test]
fn present_moved_dependent_task_blocks() {
    let (_temp, vault, day, config) = setup("bob-cli-present-blocks");
    write_file(&vault.join("work.md"), work_note());

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    let block =
        task_block_for(&json, "load-test").expect("moved D has a block");
    assert_eq!(
        block["roles"],
        serde_json::json!(["moved_dependent"]),
        "{block}"
    );
    assert!(
        !block["roles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|role| role == "moved"),
        "never reuse transfer Moved: {block}"
    );
    // Final staged identity: the JSON line matches the file and the block.
    let moved_line = json["relation_cancels"][0]["dependents"]["moved"][0]
        ["line"]
        .as_u64()
        .expect("moved line") as usize;
    let work = read(&vault, "work.md");
    let actual = work
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("#task") && line.contains("^load-test"))
        .map(|(index, _)| index + 1)
        .expect("D in final file");
    assert_eq!(moved_line, actual, "report line is final:\n{work}");
    assert_eq!(
        block["line"], moved_line,
        "block tracks final line: {block}"
    );
    // Before-image shows the rewritten Depends-On line.
    let lines = block["lines"].as_array().expect("block lines");
    assert!(
        lines.iter().any(|line| line["text"]
            .as_str()
            .unwrap_or_default()
            .contains("DEPENDS ON")
            && line["text"]
                .as_str()
                .unwrap_or_default()
                .contains("graphql")),
        "preview shows rewritten Depends-On: {block}"
    );
}

#[test]
fn present_fanout_task_block_is_deduplicated() {
    let (_temp, vault, day, config) = setup("bob-cli-present-fanout-blocks");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task gRPC API [id:: grpc] ^grpc\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\" ~work:grpc|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 2, "{deps}");
    let count = json["task_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["block_id"] == "load-test")
        .count();
    assert_eq!(count, 1, "one deduplicated moved_dependent block: {json}");
    let block = task_block_for(&json, "load-test").expect("moved D block");
    assert_eq!(block["roles"], serde_json::json!(["moved_dependent"]));
}
