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
    "    - {label: duplicate of, dependents: move}\n",
    "    - replaced by\n",
    "    - {label: superseded by, dependents: move}\n",
    "  complete_labels:\n",
    "    - implemented by\n",
    "    - {label: verified by, dependents: move}\n",
    "    - {label: extended by, dependents: move}\n",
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
    describe_relation_labels(
        &vault,
        &[
            "duplicate of",
            "superseded by",
            "implemented by",
            "see",
            "verified by",
            "extended by",
        ],
    );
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

fn snapshot_all(vault: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut stack = vec![vault.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(&directory).expect("read vault directory") {
            let path = entry.expect("vault entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(vault)
                    .expect("vault-relative path")
                    .to_string_lossy()
                    .into_owned();
                entries
                    .push((relative, fs::read(path).expect("read vault file")));
            }
        }
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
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
    let before_dry = snapshot_all(vault);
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
    assert_eq!(
        snapshot_all(vault),
        before_dry,
        "moving-close dry run writes no vault files"
    );
    assert_eq!(dry["dry_run"], true);
    let real: serde_json::Value = run(false);
    assert_eq!(real["dry_run"], false);
    // A `^prj` cancel settles project lifecycles only after the real commit
    // (`docs/projects.md` _Cancelling a project_); the dry run never
    // previews that settle, so its receipts and warning are real-run only.
    let mut comparable = real.clone();
    if let Some(object) = comparable.as_object_mut() {
        object.remove("project_cascades");
    }
    if let Some(serde_json::Value::Array(warnings)) =
        comparable.get_mut("warnings")
    {
        warnings.retain(|warning| {
            !warning
                .as_str()
                .is_some_and(|text| text.contains("lifecycle settling"))
        });
    }
    let mut masked = dry.clone();
    masked["dry_run"] = serde_json::Value::Bool(false);
    if let Some(serde_json::Value::Array(items)) = masked.get_mut("captures") {
        for item in items {
            item["dry_run"] = serde_json::Value::Bool(false);
        }
    }
    strip_dry_run_only_fields(&mut masked);
    strip_dry_run_only_fields(&mut comparable);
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
        masked, comparable,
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

fn reconcile(vault: &Path, day: &Path, dry_run: bool) -> serde_json::Value {
    let mut command = bob_command();
    command
        .args(["task", "reconcile", "--format", "json", "-r", "0"])
        .arg("--bob-dir")
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run reconcile");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("reconcile JSON")
}

fn reconcile_dry(vault: &Path, day: &Path) -> serde_json::Value {
    reconcile(vault, day, true)
}

fn assert_reconcile_no_changes(result: &serde_json::Value) {
    for key in [
        "marked_next",
        "marked_in_progress",
        "cleared",
        "cleared_in_progress",
        "marked_blocked",
        "unblocked",
        "struck_completed_references",
        "embedded_completed_references",
        "moved_completed_references",
        "marker_added_references",
        "marker_removed_references",
        "removed_canceled_references",
        "consumed_blocked_references",
        "removed_duplicate_lines",
        "removed_empty_pomodoros",
        "grouped_task_sections",
        "dependency_projection_updates",
        "adopted_dependency_lines",
        "healed_dependency_links",
        "canonicalized_dependency_lines",
        "blocks_line_updates",
        "minted_dependent_block_ids",
        "linked_from_line_updates",
        "minted_relation_source_block_ids",
        "prj_is_blocked_tags_added",
        "prj_is_blocked_tags_stripped",
        "unblocked_fields_written",
        "unblocked_fields_pruned",
        "settled",
        "sorted_pomodoros",
        "coalesced_pomodoros",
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
fn moving_close_onto_bare_id_target_is_reconcile_noop() {
    let (_temp, vault, day, config) = setup("bob-cli-move-bare-id");
    write_file(&vault.join("work.md"), work_note());

    capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    let work = read(&vault, "work.md");
    let dependent = work
        .lines()
        .find(|line| line.contains("#task Load test REST"))
        .expect("dependent row");
    assert!(
        dependent.contains("[dependsOn:: graphql]"),
        "D keeps T's existing id:\n{work}"
    );
    assert!(
        !dependent.contains("work__graphql"),
        "D must not synthesize T's canonical id:\n{work}"
    );
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));
}

#[test]
fn moving_close_preserves_extra_prerequisite_bare_id() {
    let (_temp, vault, day, config) = setup("bob-cli-move-extra-prereq");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Extra [id:: x] ^x\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [?] #task Load test REST [id:: load-test] [dependsOn:: rest, x] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] • [[#^x]]\n",
        ),
    );

    capture_json(
        &vault,
        &day,
        &config,
        "@work+rest ~work:graphql|\"superseded by\"",
    );
    let work = read(&vault, "work.md");
    let dependent = work
        .lines()
        .find(|line| line.contains("#task Load test REST"))
        .expect("dependent row");
    assert!(
        dependent.contains("[dependsOn:: graphql, x]"),
        "D keeps T's id and X's existing id:\n{work}"
    );
    assert!(
        !dependent.contains("work__x") && !dependent.contains("work__graphql"),
        "D must not synthesize canonical ids:\n{work}"
    );
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));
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
        "@work+rest ~work:other|\"replaced by\" ~work:graphql|\"superseded by\"",
    );
    let cancel = &json["relation_cancels"][0];
    assert_eq!(
        cancel["labels"],
        serde_json::json!(["replaced by", "superseded by"]),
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
        "@work+rest ~work:graphql|\"replaced by\"",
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

#[test]
fn research_cases_a_b_d_and_e_hold_dependents_on_their_targets() {
    // Vault cases A/B/D/E: verified-by Roost, superseded WhisperFlow,
    // duplicate-of Real ID, and both Video verification dependents.
    for (case, source, label, complete, dependent_ids) in [
        (
            "A-roost",
            "Roost skill",
            "verified by",
            true,
            vec!["skill-check"],
        ),
        (
            "B-whisperflow",
            "WhisperFlow rewrite",
            "superseded by",
            false,
            vec!["restore-whisperflow"],
        ),
        (
            "D-real-id",
            "Original ID flow",
            "duplicate of",
            false,
            vec!["real-id-check"],
        ),
        (
            "E-video",
            "Video export",
            "verified by",
            true,
            vec!["video-e2e", "video-upload"],
        ),
    ] {
        let (_temp, vault, day, config) =
            setup(&format!("bob-cli-move-case-{case}"));
        let mut note = String::from(
            "- [ ] #task Replacement [id:: replacement] ^replacement\n",
        );
        note.push_str(&format!(
            "- [ ] #task {source} [id:: source] ^source\n  - 🧱 **BLOCKS:** "
        ));
        note.push_str(
            &dependent_ids
                .iter()
                .map(|id| format!("[[#^{id}]]"))
                .collect::<Vec<_>>()
                .join(" • "),
        );
        note.push('\n');
        for id in &dependent_ids {
            note.push_str(&format!(
                "- [?] #task {id} [id:: {id}] [dependsOn:: source] ^{id}\n  - ⛓️ **DEPENDS ON:** [[#^source]]\n"
            ));
        }
        write_file(&vault.join("work.md"), &note);

        let draft = format!("@work+source ~work:replacement|\"{label}\"");
        let extra = if complete {
            &["-p", "none"][..]
        } else {
            &[][..]
        };
        let json = capture_json_with(&vault, &day, &config, &draft, extra);
        let close = if complete {
            &json["relation_completes"][0]
        } else {
            &json["relation_cancels"][0]
        };
        let deps = &close["dependents"];
        assert_eq!(
            deps["moved"].as_array().unwrap().len(),
            dependent_ids.len(),
            "{case}: {deps}"
        );
        assert!(
            deps["stayed"].as_array().unwrap().is_empty(),
            "{case}: {deps}"
        );
        for row in deps["moved"].as_array().unwrap() {
            assert_eq!(
                row["target"]["block_id"], "replacement",
                "{case}: {row}"
            );
            assert_eq!(row["target"]["text"], "Replacement", "{case}: {row}");
            assert!(
                close["message"].as_str().unwrap().contains(source),
                "{case}: {close}"
            );
        }
        assert_eq!(
            deps["moved"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["block_id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            dependent_ids
        );
        let work = read(&vault, "work.md");
        assert!(
            work.contains("  - ⛓️ **DEPENDS ON:** [[#^replacement]]"),
            "{case}: {work}"
        );
        assert!(
            work.contains(if complete {
                "- [x] #task"
            } else {
                "- [-] #task"
            }),
            "{case}: {work}"
        );
        assert!(
            !work.contains("[unblocked::"),
            "{case}: moved dependents are never recovered: {work}"
        );
    }
}

#[test]
fn intro_cycle_stays_on_source_and_uses_normal_recovery() {
    let (_temp, vault, day, config) = setup("bob-cli-move-case-c-intro-cycle");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Write introduction [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:** [[#^new-intro]]\n",
            "- [?] #task Write the new introduction [id:: replacement] [dependsOn:: new-intro] ^replacement\n",
            "  - ⛓️ **DEPENDS ON:** [[#^new-intro]]\n",
            "- [?] #task Write last [fresh:: 2026-10-14] [dependsOn:: source] [id:: new-intro] ^new-intro\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"superseded by\"",
    );
    let cancel = &json["relation_cancels"][0];
    let deps = &cancel["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{deps}");
    assert_eq!(deps["stayed"][0]["block_id"], "new-intro", "{deps}");
    assert_eq!(deps["stayed"][0]["reason"], "cycle", "{deps}");
    assert_eq!(cancel["recovered"][0]["block_id"], "new-intro", "{json}");
    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [ ] #task Write last"),
        "stayed dependent recovers: {work}"
    );
    assert!(
        work.contains("[unblocked:: 2026-10-14]"),
        "ordinary recovery keeps its freshness receipt: {work}"
    );
}

#[test]
fn staged_close_chain_moves_s1_to_s2_to_s3() {
    for (label, effect_key) in [
        ("superseded by", "relation_cancels"),
        ("verified by", "relation_completes"),
    ] {
        let (_temp, vault, day, config) =
            setup(&format!("bob-cli-move-staged-chain-{effect_key}"));
        write_file(
            &vault.join("work.md"),
            concat!(
                "- [ ] #task First [id:: s1] ^s1\n",
                "  - 🧱 **BLOCKS:** [[#^dependent]]\n",
                "- [ ] #task Second [id:: s2] ^s2\n",
                "- [ ] #task Third [id:: s3] ^s3\n",
                "- [?] #task Dependent [id:: dependent] [dependsOn:: s1] ^dependent\n",
                "  - ⛓️ **DEPENDS ON:** [[#^s1]]\n",
            ),
        );

        let draft = format!(
            "@work+s1 ~work:s2|\"{label}\"\n\n@work+s2 ~work:s3|\"{label}\""
        );
        let json = capture_json(&vault, &day, &config, &draft);
        let captures = json["captures"].as_array().unwrap();
        assert_eq!(captures.len(), 2, "{label}: {json}");
        let first = &captures[0][effect_key][0];
        let second = &captures[1][effect_key][0];
        assert_eq!(
            first["dependents"]["moved"][0]["target"]["block_id"], "s2",
            "{label}: {json}"
        );
        assert_eq!(
            second["dependents"]["moved"][0]["target"]["block_id"], "s3",
            "{label}: {json}"
        );
        // Both moved rows must name the final dependent line (11), not the
        // stale intermediate line 8 that points at Third.
        assert_eq!(
            first["dependents"]["moved"][0]["line"], 11,
            "{label} first row must be finalized: {json}"
        );
        assert_eq!(
            second["dependents"]["moved"][0]["line"], 11,
            "{label} second row must be finalized: {json}"
        );
        let work = read(&vault, "work.md");
        assert!(
            work.contains("⛓️ **DEPENDS ON:** [[#^s3]]"),
            "{label} later staged close sees earlier move: {work}"
        );
        assert!(
            work.contains("🧱 **MOVED:** [[#^dependent]] → [[#^s2]]"),
            "{label} S1 records its own target: {work}"
        );
        assert!(
            work.contains("🧱 **MOVED:** [[#^dependent]] → [[#^s3]]"),
            "{label} S2 records the next target: {work}"
        );
        // Every moved row must match the final note bytes and its task block.
        for (index, row_holder) in [&first, &second].iter().enumerate() {
            let moved = &row_holder["dependents"]["moved"][0];
            let path = moved["path"].as_str().unwrap();
            let line = moved["line"].as_u64().unwrap() as usize;
            let block_id = moved["block_id"].as_str().unwrap();
            let contents = read(&vault, path);
            let actual = contents.lines().nth(line - 1).unwrap_or("<missing>");
            assert!(
                actual.contains(&format!("^{block_id}")),
                "{label} capture {index} moved line {line} must hold ^{block_id}: {actual} in {contents}"
            );
        }
    }
}

#[test]
fn cross_note_chain_moves_s1_to_s2_to_s3_with_cancel_and_complete() {
    for (label, effect_key) in [
        ("superseded by", "relation_cancels"),
        ("verified by", "relation_completes"),
    ] {
        let (_temp, vault, day, config) =
            setup(&format!("bob-cli-move-cross-chain-{effect_key}"));
        write_file(
            &vault.join("s1.md"),
            concat!(
                "- [ ] #task First [id:: s1] ^s1\n",
                "  - 🧱 **BLOCKS:** [[d#^dependent]]\n",
            ),
        );
        write_file(&vault.join("s2.md"), "- [ ] #task Second [id:: s2] ^s2\n");
        write_file(&vault.join("s3.md"), "- [ ] #task Third [id:: s3] ^s3\n");
        write_file(
            &vault.join("d.md"),
            concat!(
                "- [?] #task Dependent [id:: dependent] [dependsOn:: s1] ^dependent\n",
                "  - ⛓️ **DEPENDS ON:** [[s1#^s1]]\n",
            ),
        );
        // Incidental mirror note: changes via LINKED FROM but never
        // participates in the move ordering.
        write_file(
            &vault.join("mirror.md"),
            concat!(
                "- [ ] #task Mirror [id:: mirror] ^mirror\n",
                "  - 🪢 **LINKS:** see [[s1#^s1]]\n",
            ),
        );

        let draft =
            format!("@s1+s1 ~s2:s2|\"{label}\"\n\n@s2+s2 ~s3:s3|\"{label}\"");
        let before =
            snapshot(&vault, &["s1.md", "s2.md", "s3.md", "d.md", "mirror.md"]);
        let json = capture_json(&vault, &day, &config, &draft);
        let captures = json["captures"].as_array().unwrap();
        assert_eq!(captures.len(), 2, "{label}: {json}");
        assert_eq!(
            captures[0][effect_key][0]["dependents"]["moved"][0]["target"]
                ["block_id"],
            "s2",
            "{label}: {json}"
        );
        assert_eq!(
            captures[1][effect_key][0]["dependents"]["moved"][0]["target"]
                ["block_id"],
            "s3",
            "{label}: {json}"
        );
        // Final obligation: S3 before D before retired S1/S2.
        let d = read(&vault, "d.md");
        assert!(d.contains("[[s3#^s3]]"), "{label} D must wait on S3: {d}");
        let s1 = read(&vault, "s1.md");
        let s2 = read(&vault, "s2.md");
        assert!(
            s1.contains("→ [[s2#^s2]]"),
            "{label} S1 keeps its own historical target: {s1}"
        );
        assert!(
            s2.contains("→ [[s3#^s3]]"),
            "{label} S2 keeps its own historical target: {s2}"
        );
        assert!(
            s1.contains("- [-]") || s1.contains("- [x]"),
            "{label} S1 must be closed: {s1}"
        );
        assert!(
            s2.contains("- [-]") || s2.contains("- [x]"),
            "{label} S2 must be closed: {s2}"
        );
        // Report lines must match final bytes.
        for cap in captures {
            let moved = &cap[effect_key][0]["dependents"]["moved"][0];
            let path = moved["path"].as_str().unwrap();
            let line = moved["line"].as_u64().unwrap() as usize;
            let block_id = moved["block_id"].as_str().unwrap();
            let contents = read(&vault, path);
            let actual = contents.lines().nth(line - 1).unwrap_or("<missing>");
            assert!(
                actual.contains(&format!("^{block_id}")),
                "{label} moved line {line} must hold ^{block_id}: {actual}"
            );
        }
        // Mirror note must not have forced a total order: it still commits
        // with its own LINKED FROM update and no cycle error.
        let mirror = read(&vault, "mirror.md");
        assert!(
            mirror.contains("Mirror"),
            "{label} incidental mirror survives: {mirror}"
        );
        drop(before);
    }
}

#[test]
fn cross_note_chain_shared_target_and_rollback_on_retired_source() {
    let (_temp, vault, day, config) =
        setup("bob-cli-move-cross-shared-rollback");
    write_file(
        &vault.join("s1.md"),
        concat!(
            "- [ ] #task First [id:: s1] ^s1\n",
            "  - 🧱 **BLOCKS:** [[d#^dependent]]\n",
        ),
    );
    write_file(
        &vault.join("s2.md"),
        concat!(
            "- [ ] #task Second [id:: s2] ^s2\n",
            "  - 🧱 **BLOCKS:** [[d#^dependent]]\n",
        ),
    );
    write_file(&vault.join("s3.md"), "- [ ] #task Third [id:: s3] ^s3\n");
    write_file(
        &vault.join("d.md"),
        concat!(
            "- [?] #task Dependent [id:: dependent] [dependsOn:: s1] ^dependent\n",
            "  - ⛓️ **DEPENDS ON:** [[s1#^s1]]\n",
        ),
    );
    // Shared target across sources: both S1 and S2 move D to S3 in one batch.
    let json = capture_json(
        &vault,
        &day,
        &config,
        "@s1+s1 ~s3:s3|\"superseded by\"\n\n@s2+s2 ~s3:s3|\"superseded by\"",
    );
    assert_eq!(json["captures"].as_array().unwrap().len(), 2, "{json}");
    let d = read(&vault, "d.md");
    assert!(d.contains("[[s3#^s3]]"), "shared target wins: {d}");

    // Rollback: a second item that contradicts the retired source refuses
    // the whole batch, leaving every note byte-identical. The failure is at
    // the retired source S1, proving the staged S1/S2/D writes roll back.
    let (_temp2, vault2, day2, config2) = setup("bob-cli-move-cross-rollback");
    write_file(
        &vault2.join("s1.md"),
        concat!(
            "- [ ] #task First [id:: s1] ^s1\n",
            "  - 🧱 **BLOCKS:** [[d#^dependent]]\n",
        ),
    );
    write_file(&vault2.join("s2.md"), "- [ ] #task Second [id:: s2] ^s2\n");
    write_file(
        &vault2.join("d.md"),
        concat!(
            "- [?] #task Dependent [id:: dependent] [dependsOn:: s1] ^dependent\n",
            "  - ⛓️ **DEPENDS ON:** [[s1#^s1]]\n",
        ),
    );
    let before2 = snapshot(&vault2, &["s1.md", "s2.md", "d.md"]);
    let (code, error) = capture_fail_code(
        &vault2,
        &day2,
        &config2,
        "@s1+s1 ~s2:s2|\"superseded by\"\n\n@s1+s1 ~s2:s2|\"verified by\"",
    );
    assert!(
        !code.is_empty() || !error.is_empty(),
        "opposite effects on retired S1 must refuse"
    );
    assert_unchanged(&vault2, &before2);
}

#[test]
fn identical_title_idless_stays_keep_their_occurrence() {
    let (_temp, vault, day, config) = setup("bob-cli-move-idless-identical");
    // Two idless dependents share one title and both stay because the
    // replacement is closed. A second close inserts lines above them, so a
    // first-match-by-title fallback would point both stays at the same row.
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [x] #task Closed replacement [id:: replacement] [completion:: 2026-10-01] ^replacement\n",
            "- [ ] #task Source [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:** [[#^same1]]\n",
            "  - 🧱 **BLOCKS:** [[#^same2]]\n",
            "- [?] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
            "- [?] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
            "- [?] #task Dependent [id:: dependent] [dependsOn:: source] ^dependent\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ),
    );
    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"superseded by\"\n\n@work+source ~work:replacement|\"duplicate of\"",
    );
    let work = read(&vault, "work.md");
    let mut idless_lines = Vec::new();
    for cap in json["captures"].as_array().unwrap() {
        for key in ["relation_cancels", "relation_completes"] {
            let Some(rows) = cap.get(key).and_then(|v| v.as_array()) else {
                continue;
            };
            for row in rows {
                let Some(deps) = row.get("dependents") else {
                    continue;
                };
                for stayed in deps["stayed"].as_array().unwrap_or(&vec![]) {
                    if !stayed["block_id"].as_str().unwrap_or("").is_empty() {
                        continue;
                    }
                    if stayed["text"].as_str() != Some("Same title") {
                        continue;
                    }
                    let line = stayed["line"].as_u64().unwrap() as usize;
                    let actual =
                        work.lines().nth(line - 1).unwrap_or("<missing>");
                    assert!(
                        actual.contains("Same title"),
                        "idless stay line {line} must hold Same title: {actual} in {work}"
                    );
                    idless_lines.push(line);
                }
            }
        }
    }
    // Both identical stays must be reported, at distinct final lines.
    idless_lines.sort();
    idless_lines.dedup();
    assert!(
        idless_lines.len() >= 2,
        "identical idless stays must stay distinct: {idless_lines:?} in {work}"
    );
}

#[test]
fn unavailable_target_stays_compose_with_close_for_closed_archived_event_and_previous_daily_targets(
) {
    for (case, verdict, target_path, target_text, event_target, previous_daily) in [
        ("closed", "closed", "work.md", "- [x] #task Closed replacement [id:: replacement] [completion:: 2026-10-01] ^replacement\n", false, false),
        ("archived", "archived", "done/replacement.md", "- [x] #task Archived replacement [id:: replacement] [completion:: 2026-10-01] ^replacement\n", false, false),
        ("event", "event_task", "day.md", "## Events\n- [ ] #task **0800-0830** Standup ^replacement\n", true, false),
        ("previous-daily", "read_only", "2026/20261013.md", "- [ ] #task Yesterday replacement [id:: replacement] ^replacement\n", false, true),
    ] {
        let (_temp, vault, day, config) = setup(&format!("bob-cli-move-unavailable-{case}"));
        let canonical_day = vault.join("2026/20261014.md");
        if event_target {
            write_file(&canonical_day, &format!("{DAY}{target_text}"));
        } else if previous_daily {
            write_file(&canonical_day, DAY);
            write_file(&vault.join(target_path), target_text);
        } else if target_path != "work.md" {
            write_file(&vault.join(target_path), target_text);
        }
        let mut work = String::new();
        if target_path == "work.md" {
            work.push_str(target_text);
        }
        work.push_str(concat!(
            "- [ ] #task Source [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:** [[#^dependent]]\n",
            "- [?] #task Waiting [id:: dependent] [dependsOn:: source] ^dependent\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ));
        write_file(&vault.join("work.md"), &work);
        let target_note = if event_target { "2026/20261014" } else if previous_daily { "2026/20261013" } else if target_path.starts_with("done/") { "done/replacement" } else { "work" };
        let draft = format!(r#"@work+source ~{target_note}:replacement|"superseded by""#);
        let current_day = if event_target || previous_daily {
            &canonical_day
        } else {
            &day
        };
        let json = capture_json(
            &vault,
            current_day,
            &config,
            &draft,
        );
        let deps = &json["relation_cancels"][0]["dependents"];
        assert_eq!(deps["target_verdict"], verdict, "{case}: {deps}");
        assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{case}: {deps}");
        assert_eq!(deps["stayed"][0]["reason"], "target_unavailable", "{case}: {deps}");
        assert!(read(&vault, "work.md").contains("- [ ] #task Waiting"), "normal close recovers the stay: {}", read(&vault, "work.md"));
    }
}

#[test]
fn moving_a_project_dependent_does_not_add_edges_to_residents() {
    let (_temp, vault, day, config) = setup("bob-cli-move-project-dependent");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Replacement [id:: replacement] ^replacement\n",
            "- [ ] #task Old approach [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:** [[project#^prj]]\n",
        ),
    );
    write_file(
        &vault.join("project.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n",
            "- [?] #task Roost project [id:: prj] [dependsOn:: work__source] ^prj\n",
            "  - ⛓️ **DEPENDS ON:** [[work#^source]]\n",
            "- [?] #task Resident [id:: resident] #prj_is_blocked ^resident\n",
        ),
    );
    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"][0]["path"], "project.md", "{deps}");
    assert_eq!(deps["moved"][0]["block_id"], "prj", "{deps}");
    let project = read(&vault, "project.md");
    assert!(
        project.contains("[dependsOn:: replacement]"),
        "project task moves once: {project}"
    );
    let resident = project
        .lines()
        .skip_while(|line| !line.contains("#task Resident"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        project.contains("- [?] #task Resident")
            && !resident.contains("DEPENDS ON:"),
        "residents receive no manufactured edge: {project}"
    );
}

#[test]
fn project_internal_and_previous_daily_stays_remain_close_safe() {
    {
        let (_temp, vault, day, config) =
            setup("bob-cli-move-project-internal");
        write_file(
            &vault.join("work.md"),
            concat!(
                "- [ ] #task Source [id:: work__source] ^source\n",
                "  - 🧱 **BLOCKS:** [[project#^prj]]\n",
            ),
        );
        write_file(
            &vault.join("project.md"),
            concat!(
                "---\ntype: [[project]]\nstatus: wip\n---\n",
                "- [ ] #task Resident target [id:: project__target] ^target\n",
                "- [?] #task Project dependent [fresh:: 2026-10-14] [dependsOn:: work__source] [id:: project__prj] ^prj\n",
                "  - ⛓️ **DEPENDS ON:** [[work#^source]]\n",
            ),
        );
        let json = capture_json(
            &vault,
            &day,
            &config,
            "@work+source ~project:target|\"superseded by\"",
        );
        let deps = &json["relation_cancels"][0]["dependents"];
        assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{deps}");
        assert_eq!(deps["stayed"][0]["reason"], "project_internal", "{deps}");
    }

    {
        let (_temp, vault, _day, config) =
            setup("bob-cli-move-previous-daily-dependent");
        let current = vault.join("2026/20261014.md");
        let previous = vault.join("2026/20261013.md");
        write_file(&current, DAY);
        write_file(
            &vault.join("work.md"),
            concat!(
                "- [ ] #task Replacement [id:: work__replacement] ^replacement\n",
                "- [ ] #task Source [id:: work__source] ^source\n",
                "  - 🧱 **BLOCKS:** [[2026/20261013#^leftover]]\n",
            ),
        );
        write_file(
            &previous,
            concat!(
                "- [?] #task Yesterday leftover [fresh:: 2026-10-13] [dependsOn:: work__source] [id:: previous__leftover] ^leftover\n",
                "  - ⛓️ **DEPENDS ON:** [[work#^source]]\n",
            ),
        );
        let json = capture_json(
            &vault,
            &current,
            &config,
            "@work+source ~work:replacement|\"superseded by\"",
        );
        let deps = &json["relation_cancels"][0]["dependents"];
        assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{deps}");
        assert_eq!(deps["stayed"][0]["reason"], "read_only", "{deps}");
        let previous = read(&vault, "2026/20261013.md");
        assert!(
            previous.contains("[dependsOn:: work__source]")
                && !previous.contains("[dependsOn:: work__replacement]"),
            "the previous-daily dependent stays on S rather than moving to T: {previous}"
        );
    }
}

#[test]
fn idless_dependent_gets_an_id_only_when_the_move_is_accepted() {
    let (_temp, vault, day, config) = setup("bob-cli-move-idless");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Replacement [id:: replacement] ^replacement\n",
            "- [ ] #task Source [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:**\n",
            "- [?] #task Waiting [dependsOn:: source] [id:: waiting]\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 1, "{deps}");
    let minted = deps["moved"][0]["block_id"]
        .as_str()
        .expect("minted block ID");
    assert!(
        !minted.is_empty(),
        "the accepted move mints an anchor: {deps}"
    );
    assert_eq!(deps["moved"][0]["minted_block_id"], true, "{deps}");
    let work = read(&vault, "work.md");
    assert!(
        work.contains("[id:: waiting]"),
        "task ID remains intact: {work}"
    );
    assert!(
        work.contains(&format!("^{minted}")),
        "accepted move mints an anchor: {work}"
    );
    assert!(work.contains("[dependsOn:: replacement]"), "{work}");
}

#[test]
fn closing_a_project_source_moves_its_edge_without_linking_residents() {
    let (_temp, vault, day, config) = setup("bob-cli-move-project-source");
    write_file(
        &vault.join("project.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n",
            "- [ ] #task Project source [id:: project__source] ^prj\n",
            "  - 🧱 **BLOCKS:** [[work#^dependent]]\n",
            "- [?] #task Resident [fresh:: 2026-10-14] [id:: resident] #prj_is_blocked ^resident\n",
        ),
    );
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Replacement [id:: replacement] ^replacement\n",
            "- [?] #task Waiting [fresh:: 2026-10-14] [dependsOn:: project__source] [id:: dependent] ^dependent\n",
            "  - ⛓️ **DEPENDS ON:** [[project#^prj]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@project+prj ~work:replacement|\"superseded by\"",
    );
    let deps = &json["relation_cancels"][0]["dependents"];
    assert_eq!(deps["moved"][0]["block_id"], "dependent", "{deps}");
    let project = read(&vault, "project.md");
    let resident = project
        .lines()
        .skip_while(|line| !line.contains("#task Resident"))
        .next()
        .expect("resident line");
    assert!(
        !resident.contains("dependsOn::"),
        "resident has no authored edge: {resident}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("[dependsOn:: replacement]"),
        "dependent moves once: {work}"
    );
}

#[test]
fn relation_tree_close_moves_only_the_source_dependents() {
    let (_temp, vault, day, config) = setup("bob-cli-move-tree-close-limit");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Replacement [id:: replacement] ^replacement\n",
            "- [ ] #task Source [id:: source] ^source\n",
            "  - ![[child#^child]]\n",
            "  - 🧱 **BLOCKS:** [[#^direct]]\n",
            "- [?] #task Direct dependent [fresh:: 2026-10-14] [dependsOn:: source] [id:: direct] ^direct\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ),
    );
    write_file(
        &vault.join("child.md"),
        concat!(
            "- [ ] #task Embedded child [id:: child] ^child\n",
            "- [?] #task Child dependent [fresh:: 2026-10-14] [dependsOn:: child] [id:: child-waiter] ^child-waiter\n",
            "  - ⛓️ **DEPENDS ON:** [[#^child]]\n",
        ),
    );

    let json = capture_json_with(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"verified by\"",
        &["-p", "none"],
    );
    let close = &json["relation_completes"][0];
    let deps = &close["dependents"];
    assert_eq!(
        deps["moved"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["block_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["direct"],
        "only S's own dependent moves: {deps}"
    );
    let child = read(&vault, "child.md");
    assert!(
        child.contains("- [x] #task Embedded child"),
        "tree completion still closes the embedded child: {child}"
    );
    assert!(
        child.contains("- [ ] #task Child dependent"),
        "the embedded child's dependent recovers normally: {child}"
    );
    assert!(
        child.contains("[unblocked:: 2026-10-14]"),
        "ordinary tree recovery retains its receipt: {child}"
    );
    assert!(
        !deps["moved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["block_id"] == "child-waiter"),
        "embedded descendants are outside the moving source's edge set"
    );
}

#[test]
fn source_dependent_and_malformed_stays_keep_their_normal_close_behavior() {
    let (_temp, vault, day, config) = setup("bob-cli-move-stays");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [ ] #task Source [id:: source] ^source\n",
            "  - 🧱 **BLOCKS:** [[#^replacement]] • [[#^malformed]]\n",
            "- [?] #task Replacement [fresh:: 2026-10-14] [dependsOn:: source] [id:: replacement] ^replacement\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
            "- [?] #task Malformed edge [fresh:: 2026-10-14] [dependsOn:: source] [id:: malformed] ^malformed\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]] until Friday\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "@work+source ~work:replacement|\"superseded by\"",
    );
    let cancel = &json["relation_cancels"][0];
    let deps = &cancel["dependents"];
    assert_eq!(deps["moved"].as_array().unwrap().len(), 0, "{deps}");
    assert_eq!(deps["stayed"][0]["block_id"], "replacement", "{deps}");
    assert_eq!(deps["stayed"][0]["reason"], "is_target", "{deps}");
    assert_eq!(deps["stayed"][1]["block_id"], "malformed", "{deps}");
    assert_eq!(deps["stayed"][1]["reason"], "malformed_line", "{deps}");
    assert_eq!(
        json["warnings"][0]["code"], "relation_dependent_not_moved",
        "{json}"
    );
    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [ ] #task Replacement"),
        "source dependent recovers normally: {work}"
    );
    assert!(
        work.contains("- [ ] #task Malformed edge"),
        "malformed stay uses ordinary recovery: {work}"
    );
}

#[test]
fn moving_close_is_reconcile_noop_and_moved_is_history_only() {
    let (_temp, vault, day, config) = setup("bob-cli-move-invariants");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [?] #task Replacement [id:: work__target] [dependsOn:: work__cycle] ^target\n",
            "  - ⛓️ **DEPENDS ON:** [[#^cycle]]\n",
            "- [ ] #task Source [id:: work__source] ^source\n",
            "  - 🧱 **BLOCKS:** [[#^d1]] • [[#^d2]] • [[#^cycle]]\n",
            "- [?] #task First dependent [fresh:: 2026-10-01] [keeps:: 2] [dependsOn:: work__source] [id:: work__d1] ^d1\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
            "- [?] #task Second dependent [id:: work__d2] [dependsOn:: work__source] ^d2\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
            "- [?] #task Cycle dependent [id:: work__cycle] [dependsOn:: work__source] ^cycle\n",
            "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
        ),
    );
    reconcile(&vault, &day, false);
    let before = reconcile_dry(&vault, &day);
    assert_reconcile_no_changes(&before);

    let json = capture_json_with(
        &vault,
        &day,
        &config,
        "@work+source ~work:target|\"verified by\"",
        &["-p", "none"],
    );
    let close = &json["relation_completes"][0];
    let deps = &close["dependents"];
    let moved = deps["moved"].as_array().unwrap();
    assert_eq!(
        moved
            .iter()
            .map(|row| row["block_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["d1", "d2"],
        "{deps}"
    );
    assert_eq!(deps["stayed"].as_array().unwrap().len(), 1, "{deps}");
    let work = read(&vault, "work.md");
    let source_block = work
        .lines()
        .skip_while(|line| !line.contains("#task Source"))
        .take_while(|line| line.starts_with("- ") || line.starts_with("  "))
        .collect::<Vec<_>>();
    let frozen_blocks = source_block
        .iter()
        .find(|line| line.contains("🧱 **BLOCKS:**"))
        .expect("source retains the stayed dependent in BLOCKS")
        .split("[[#^")
        .skip(1)
        .filter_map(|link| link.split_once("]]"))
        .map(|(block_id, _)| block_id.to_string())
        .collect::<std::collections::BTreeSet<_>>();
    let source_block_ids = deps["moved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["block_id"].as_str().unwrap().to_string())
        .chain(frozen_blocks)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        source_block_ids,
        ["d1".to_string(), "d2".to_string(), "cycle".to_string()]
            .into_iter()
            .collect(),
        "MOVED plus frozen BLOCKS accounts for every open dependent"
    );

    let first_dependent = work
        .lines()
        .find(|line| {
            line.contains("#task First dependent") && line.contains("^d1")
        })
        .expect("first dependent row");
    assert!(
        first_dependent.starts_with("- [?]"),
        "move keeps the dependent Blocked: {first_dependent}"
    );
    assert!(
        first_dependent.contains("[fresh:: 2026-10-01]")
            && first_dependent.contains("[keeps:: 2]"),
        "move preserves freshness and lane fields: {first_dependent}"
    );
    assert!(first_dependent.contains("[id:: work__d1]") && first_dependent.contains("[dependsOn:: work__target]"), "move preserves identity and changes only its prerequisite: {first_dependent}");
    assert!(
        !first_dependent.contains("[unblocked::"),
        "moved D1 never receives an unblocked stamp: {first_dependent}"
    );
    let second_dependent = work
        .lines()
        .find(|line| {
            line.contains("#task Second dependent") && line.contains("^d2")
        })
        .expect("second dependent row");
    assert!(
        second_dependent.starts_with("- [?]")
            && !second_dependent.contains("[unblocked::"),
        "second moved dependent stays Blocked without a transient recovery stamp: {second_dependent}"
    );
    assert!(
        close["task_complete"]["unblocked"]
            .as_array()
            .is_none_or(|rows| rows
                .iter()
                .all(|row| row["block_id"] != "d1" && row["block_id"] != "d2")),
        "moved rows are never offered: {close}"
    );
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));

    let shadow = _temp.path().join("without-moved");
    for (relative, bytes) in snapshot_all(&vault) {
        let path = shadow.join(&relative);
        fs::create_dir_all(path.parent().unwrap())
            .expect("create shadow folder");
        fs::write(path, bytes).expect("copy fixture file");
    }
    let copied_work = shadow.join("work.md");
    let stripped = fs::read_to_string(&copied_work)
        .expect("read copied work note")
        .lines()
        .filter(|line| !line.contains("🧱 **MOVED:**"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(copied_work, stripped).expect("remove receipts in shadow copy");
    let shadow_result = reconcile_dry(&shadow, &shadow.join("day.md"));
    assert_reconcile_no_changes(&shadow_result);
    assert_eq!(
        reconcile_dry(&vault, &day),
        shadow_result,
        "MOVED records do not affect blocking, fields, promotion, or reconcile output"
    );
}

#[test]
fn moving_and_free_close_keep_the_source_line_identical() {
    let (_temp, moving_vault, moving_day, moving_config) =
        setup("bob-cli-move-source-line");
    let (_free_temp, free_vault, free_day, free_config) =
        setup("bob-cli-free-source-line");
    let fixture = concat!(
        "- [ ] #task Prerequisite [id:: prep] ^prep\n",
        "- [ ] #task Replacement [id:: target] ^target\n",
        "- [?] #task Source [id:: source] [dependsOn:: prep] ^source\n",
        "  - ⛓️ **DEPENDS ON:** [[#^prep]]\n",
        "  - 🧱 **BLOCKS:** [[#^dependent]]\n",
        "- [?] #task Dependent [id:: dependent] [dependsOn:: source] ^dependent\n",
        "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
    );
    write_file(&moving_vault.join("work.md"), fixture);
    write_file(&free_vault.join("work.md"), fixture);
    write_file(
        &free_config,
        "relations:\n  cancel_labels:\n    - superseded by\n",
    );

    capture_json(
        &moving_vault,
        &moving_day,
        &moving_config,
        "@work+source ~work:target|\"superseded by\"",
    );
    capture_json(
        &free_vault,
        &free_day,
        &free_config,
        "@work+source ~work:target|\"superseded by\"",
    );
    let source_line = |vault: &Path| {
        read(vault, "work.md")
            .lines()
            .find(|line| {
                line.contains("#task Source") && line.contains("^source")
            })
            .expect("source line")
            .to_string()
    };
    assert_eq!(source_line(&moving_vault), source_line(&free_vault));
    let source_prerequisite = |vault: &Path| {
        read(vault, "work.md")
            .lines()
            .skip_while(|line| !line.contains("#task Source"))
            .take_while(|line| line.starts_with("- ") || line.starts_with("  "))
            .find(|line| line.contains("⛓️ **DEPENDS ON:**"))
            .expect("source prerequisite line")
            .to_string()
    };
    assert_eq!(
        source_prerequisite(&moving_vault),
        source_prerequisite(&free_vault),
        "moving does not rewrite S's own prerequisite edge"
    );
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

#[test]
fn extended_by_reverse_new_target_moves_dependent_before_complete() {
    let (_temp, vault, day, config) = setup("bob-cli-move-extended-by");
    write_file(
        &vault.join("work.md"),
        concat!(
            "- [x] #task Prerequisite [id:: e1] ^e1\n",
            "- [ ] #task E2 work [id:: e2] ^e2\n",
            "  - ⛓️ **DEPENDS ON:** [[#^e1]]\n",
            "  - 🧱 **BLOCKS:** [[integration#^int]]\n",
        ),
    );
    write_file(
        &vault.join("integration.md"),
        concat!(
            "- [?] #task Integration [id:: int] [dependsOn:: e2] ^int\n",
            "  - ⛓️ **DEPENDS ON:** [[work#^e2]]\n",
        ),
    );

    let json = capture_json(
        &vault,
        &day,
        &config,
        "E3 @work ~~work:e2|\"extended by\"",
    );
    assert_eq!(
        json["relation_completes"].as_array().unwrap().len(),
        1,
        "one complete: {json}"
    );
    let complete = &json["relation_completes"][0];
    assert_eq!(complete["source"]["block_id"], "e2", "{complete}");
    assert_eq!(
        complete["labels"],
        serde_json::json!(["extended by"]),
        "{complete}"
    );
    let minted = json["minted_relation_block_ids"][0]["block_id"]
        .as_str()
        .expect("~~ mints E3 id")
        .to_string();
    assert_eq!(complete["target"]["block_id"], minted, "{complete}");

    let deps = &complete["dependents"];
    assert_eq!(deps["target_verdict"], "accepts", "{deps}");
    assert_eq!(deps["moved"].as_array().unwrap().len(), 1, "{deps}");
    assert_eq!(deps["moved"][0]["block_id"], "int", "{deps}");
    assert_eq!(deps["moved"][0]["target"]["block_id"], minted, "{deps}");
    assert_eq!(deps["stayed"].as_array().unwrap().len(), 0, "{deps}");

    let unblocked = complete["task_complete"]["unblocked"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        unblocked.iter().all(|row| row["block_id"] != "int"),
        "moved integration is absent from recovery: {complete}"
    );

    let work = read(&vault, "work.md");
    assert!(
        work.contains("- [x] #task E2 work"),
        "E2 completes:\n{work}"
    );
    assert!(
        work.contains("🪢 **LINKS:** extended by"),
        "E2 links to E3:\n{work}"
    );
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^e1]]"),
        "E2 keeps its prerequisite:\n{work}"
    );
    assert!(
        work.contains("🧱 **MOVED:**"),
        "E2 records the move:\n{work}"
    );
    assert!(work.contains("- [ ] #task E3"), "E3 stays open:\n{work}");
    assert!(
        work.contains("🧱 **BLOCKS:** [[integration#^int]]"),
        "E3 mirrors the moved dependent:\n{work}"
    );

    let integration = read(&vault, "integration.md");
    assert!(
        integration.contains("- [?] #task Integration"),
        "integration stays Blocked:\n{integration}"
    );
    assert!(
        integration.contains(&format!("[[work#^{minted}]]")),
        "integration waits on E3:\n{integration}"
    );
    assert!(
        !integration.contains("[unblocked::"),
        "moved integration has no unblocked stamp:\n{integration}"
    );

    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));
}
