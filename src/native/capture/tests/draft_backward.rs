//! Backward draft edges (`&-` / `&^id` and the `*` / `~` / `~~`
//! forms): the planner wires them through the unchanged writers, mints
//! referenced IDs at birth, and never builds a vault dependency graph
//! for chains of newborn tasks.

use super::note_stamp_gate::request;
use super::*;

use std::ffi::OsStr;

const NOW: &str = "2026-12-21 10:00:00";

struct Fixture {
    _temp: tempfile::TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(&vault).expect("vault");
    std::fs::write(vault.join("bob.md"), "# Bob\n").expect("bob note");
    std::fs::create_dir_all(
        vault.join(".obsidian/plugins/obsidian-tasks-plugin"),
    )
    .expect("settings dir");
    std::fs::write(
        vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "taskFormat": "dataview",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","nextStatusSymbol":"x","availableAsCommand":true,"type":"TODO"},
              {"symbol":"x","name":"Done","nextStatusSymbol":" ","availableAsCommand":true,"type":"DONE"}
            ],
            "customStatuses": [
              {"symbol":"/","name":"In Progress","nextStatusSymbol":"x","availableAsCommand":true,"type":"IN_PROGRESS"},
              {"symbol":"*","name":"Next","nextStatusSymbol":"x","availableAsCommand":true,"type":"ON_HOLD"},
              {"symbol":"?","name":"Blocked","nextStatusSymbol":" ","availableAsCommand":true,"type":"ON_HOLD"},
              {"symbol":"-","name":"Canceled","nextStatusSymbol":" ","availableAsCommand":true,"type":"CANCELLED"}
            ]
          }
        }"##,
    )
    .expect("settings");
    let config = temp.path().join("config.yml");
    std::fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .expect("config");
    Fixture {
        _temp: temp,
        vault,
        config,
    }
}

fn plan(
    fixture: &Fixture,
    raw_text: &str,
) -> Result<PlannedCaptureBatch, CaptureError> {
    let _env = crate::native::env::TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(fixture.config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
    ]);
    let _scope = super::super::request_context::RequestScope::enter();
    plan_capture_batch(&request(&fixture.vault, raw_text), None)
}

fn staged_bob(batch: &PlannedCaptureBatch, fixture: &Fixture) -> String {
    let path = fixture.vault.join("bob.md");
    batch
        .text_files
        .iter()
        .find(|file| file.target == path)
        .map(|file| file.updated_target.clone())
        .expect("bob.md is staged")
}

#[test]
fn newborn_chain_builds_no_vault_graph() {
    let fixture = fixture();
    let batch = plan(
        &fixture,
        "@bob\n- One\n- Two &-\n- Three &-\n- Four &-\n- Five &-",
    )
    .expect("plan backward chain");
    assert_eq!(
        batch.graph_builds, 0,
        "chains of newborn tasks skip the vault graph"
    );
    let staged = staged_bob(&batch, &fixture);
    assert!(staged.contains("[?]"), "{staged}");
    assert!(staged.contains("DEPENDS ON"), "{staged}");
}

#[test]
fn backward_chain_matches_explicit_locators() {
    let draft = "@bob\n- Design the parser\n- Implement the parser &-\n- Write conformance tests &-";
    let fixture = fixture();
    let staged_draft =
        staged_bob(&plan(&fixture, draft).expect("plan draft"), &fixture);
    let control = "@bob\n- Design the parser ^design-parser\n- Implement the parser &bob:design-parser\n- Write conformance tests &bob:implement-parser";
    let staged_control =
        staged_bob(&plan(&fixture, control).expect("plan control"), &fixture);
    assert_eq!(
        staged_draft, staged_control,
        "backward spellings stage byte-identical notes to explicit locators"
    );
}

#[test]
fn backward_anchors_and_star_match_explicit_locators() {
    for (draft, control) in [
        (
            "@bob\n- Later ^later\n- Sooner &^later",
            "@bob\n- Later ^later\n- Sooner &bob:later",
        ),
        (
            "@bob\n- Ship\n- Announce *-",
            "@bob\n- Ship ^ship\n- Announce *bob:ship",
        ),
        (
            "@bob\n- Early ^early\n- Late *^early",
            "@bob\n- Early ^early\n- Late *bob:early",
        ),
        (
            "@bob\n- Alpha\n- Beta ~-",
            "@bob\n- Alpha ^alpha\n- Beta ~bob:alpha",
        ),
        (
            "@bob\n- Alpha ^alpha\n- Beta ~~^alpha",
            "@bob\n- Alpha ^alpha\n- Beta ~~bob:alpha",
        ),
    ] {
        let fixture = fixture();
        let staged_draft =
            staged_bob(&plan(&fixture, draft).expect("plan draft"), &fixture);
        let staged_control = staged_bob(
            &plan(&fixture, control).expect("plan control"),
            &fixture,
        );
        assert_eq!(staged_draft, staged_control, "{draft}");
    }
}

#[test]
fn forward_anchor_refuses_without_staging() {
    let fixture = fixture();
    match plan(&fixture, "@bob\n- A &^b\n- B ^b\n") {
        Ok(_) => panic!("forward refs refuse"),
        Err(error) => assert_eq!(
            error.code.as_deref(),
            Some("local_ref_forward_unsupported"),
            "{error:?}"
        ),
    }
}

#[test]
fn backward_cycle_refuses() {
    let fixture = fixture();
    match plan(&fixture, "@bob\n- A ^a &^b\n- B ^b &^a\n") {
        Ok(_) => panic!("draft cycles refuse"),
        Err(error) => assert_eq!(
            error.code.as_deref(),
            Some("local_dependency_cycle"),
            "{error:?}"
        ),
    }
}

#[test]
fn backward_edges_mark_in_draft_summaries() {
    let fixture = fixture();
    let batch = plan(&fixture, "@bob\n- Design\n- Implement &-\n- Document ~-")
        .expect("plan draft");
    let prereq = &batch.items[1]
        .result
        .dependency_update
        .as_ref()
        .expect("dependency update")
        .prerequisites;
    assert_eq!(prereq.len(), 1);
    assert!(prereq[0].in_draft);
    assert_eq!(prereq[0].draft_item, Some(0));
    let updates = &batch.items[2].result.relation_updates;
    assert_eq!(updates.len(), 1);
    assert!(updates[0].in_draft);
    assert_eq!(updates[0].draft_item, Some(1));
}
