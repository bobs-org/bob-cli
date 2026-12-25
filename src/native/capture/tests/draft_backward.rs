//! Backward draft edges (`&-` / `&^id` and the `*` / `~` / `~~`
//! forms): the planner wires them through the unchanged writers, mints
//! referenced IDs at birth, and never builds a vault dependency graph
//! for chains of newborn tasks. Existing tasks an item selects are targets
//! too, and edges to them scan the vault once.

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

/// A vault note with tasks a draft can select. `^oat` waits on `^milk`.
const HOME: &str = "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n\
    - [ ] #task Buy milk ^milk\n\
    - [?] #task Buy oat ^oat\n\
    \t- ⛓️ **DEPENDS ON:** [[#^milk]]\n\
    - [ ] #task Fix tap ^tap\n";

pub(super) fn home_fixture() -> draft_forward::Fixture {
    let fixture = draft_forward::fixture();
    std::fs::write(fixture.vault.join("home.md"), HOME).expect("home note");
    describe_labels(&fixture.vault, &["see"]);
    fixture
}

/// Both drafts stage the same notes. Returns the first one's plan.
pub(super) fn assert_same_notes(
    draft: &str,
    control: &str,
) -> PlannedCaptureBatch {
    let fixture = home_fixture();
    let plan = |raw: &str| {
        draft_forward::plan(&fixture, raw)
            .unwrap_or_else(|error| panic!("{raw:?} plans: {error:?}"))
    };
    let batch = plan(draft);
    assert_eq!(
        draft_forward::staged_map(&batch, &fixture),
        draft_forward::staged_map(&plan(control), &fixture),
        "{draft:?} stages what {control:?} does"
    );
    batch
}

/// `(in_draft, draft_item)` of each task the item's reference names.
pub(super) fn named_in_draft(
    item: &PlannedCaptureItem,
) -> Vec<(bool, Option<usize>)> {
    let result = &item.result;
    let mut named = Vec::new();
    let updates = if result.dependency_updates.is_empty() {
        result.dependency_update.as_slice()
    } else {
        &result.dependency_updates
    };
    for update in updates {
        match update.role {
            output::DependencyUpdateRole::Dependent => {
                named.extend(
                    update
                        .prerequisites
                        .iter()
                        .map(|found| (found.in_draft, found.draft_item)),
                );
            }
            output::DependencyUpdateRole::BlockedTask => named
                .push((update.dependent_in_draft, update.dependent_draft_item)),
        }
    }
    named.extend(
        result
            .relation_updates
            .iter()
            .map(|update| (update.in_draft, update.draft_item)),
    );
    named
}

#[test]
fn an_existing_task_can_be_the_previous_one() {
    for target in [
        "@home+tap a note",
        "@home+tap\n- One\n- Two",
        "@home+tap &home:milk",
        "@home+tap!",
        "@home:tap",
        "^home:tap",
    ] {
        for sigil in ["&", "*", "~", "~~"] {
            for later in ["Later @bob", "@home+milk", "@home+milk note"] {
                // `^milk` is already the first item's own prerequisite.
                if target.contains("milk") && later.contains("milk") {
                    continue;
                }
                let batch = assert_same_notes(
                    &format!("{target}\n\n{later} {sigil}-"),
                    &format!("{target}\n\n{later} {sigil}home:tap"),
                );
                assert_eq!(
                    named_in_draft(&batch.items[1]),
                    [(false, None)],
                    "{target:?} {sigil}: the capture did not create it"
                );
            }
        }
    }
}

#[test]
fn a_loop_through_the_vault_refuses() {
    let fixture = home_fixture();
    for draft in [
        // `^oat` waits on `^milk` in the vault.
        "@home+oat a note\n\n@home+milk &-",
        "@home+milk a note\n\n@home+oat *-",
        "@home+oat a note\n\nMid @bob^mid &-\n\n@home+milk &^mid",
        // The last item selects a task the first one creates, which the
        // draft's own graph holds twice.
        "A @bob^a\n\nB @bob^b &^a\n\n@bob+a &-",
        "A @bob^a\n\nB @bob^b *^a\n\n@bob+a *-",
        "A @bob^a\n\nB @bob^b &^a\n\n@bob+a note &^c\n\nC @bob^c &^b",
    ] {
        let error = draft_forward::plan(&fixture, draft)
            .err()
            .unwrap_or_else(|| panic!("{draft:?} refuses"));
        assert!(
            error.message.contains("task dependency cycle"),
            "{draft:?}: {error:?}"
        );
    }
}

#[test]
fn a_star_says_whether_the_blocked_task_is_new() {
    let fixture = home_fixture();
    let update = |draft: &str, item: usize| {
        let batch = draft_forward::plan(&fixture, draft).expect("plans");
        serde_json::to_value(&batch.items[item].result.dependency_update)
            .expect("update JSON")
    };
    for (draft, item, creator) in [
        ("@bob\n- A\n- B *-", 1, 0),
        ("@bob\n- B *^a\n- A ^a", 0, 1),
        ("@home+milk *^a\n\nA @bob^a", 0, 1),
    ] {
        let update = update(draft, item);
        assert_eq!(update["role"], "blocked_task", "{draft:?}");
        assert_eq!(update["dependent_in_draft"], true, "{draft:?}");
        assert_eq!(update["dependent_draft_item"], creator, "{draft:?}");
    }
    for draft in [
        "B @bob *home:tap",
        "@home+tap note\n\nB @bob *-",
        "B @bob &home:tap",
    ] {
        let item = draft.matches("\n\n").count();
        let update = update(draft, item);
        assert!(update.get("dependent_in_draft").is_none(), "{draft:?}");
        assert!(update.get("dependent_draft_item").is_none(), "{draft:?}");
    }
}

#[test]
fn a_task_born_in_the_draft_is_stamped_fresh_only_by_its_own_line() {
    let fixture = home_fixture();
    for (draft, stamped) in [
        ("@bob\n- A ^a\n- B *^a", false),
        ("@bob\n- A ^a\n- B *-", false),
        ("@bob\n- B *^a\n- A ^a", false),
        ("@bob\n- A ^a %f\n- B *^a", true),
        ("@bob\n- A ^a %f0\n- B *^a", true),
        ("@bob\n- B *^a\n- A ^a %f", true),
        ("@bob\n- B *^a\n- A ^a %f0", true),
    ] {
        let batch = draft_forward::plan(&fixture, draft).expect("plans");
        let bob = &draft_forward::staged_map(&batch, &fixture)["bob.md"];
        let line = project_rows::task(bob, "a");
        assert!(line.starts_with("- [?]"), "{draft:?}: {line}");
        assert_eq!(
            line.contains("[fresh:: 2026-12-21]"),
            stamped,
            "{draft:?}: {line}"
        );
    }
}

/// `count` area notes of three tasks each, beside [`HOME`].
fn write_areas(fixture: &draft_forward::Fixture, count: usize) {
    for area in 0..count {
        let tasks: String = (0..3)
            .map(|task| format!("- [ ] #task Area {area} {task} ^t{task}\n"))
            .collect();
        std::fs::write(
            fixture.vault.join(format!("area_{area}.md")),
            format!("# Area {area}\n\n{tasks}"),
        )
        .expect("area note");
    }
}

#[test]
fn vault_edges_scan_each_unchanged_note_once() {
    let mut scanned = Vec::new();
    for notes in [12, 48] {
        for edges in [2, 8] {
            let fixture = home_fixture();
            write_areas(&fixture, notes);
            let draft: String = (0..edges)
                .map(|edge| format!("Thing {edge} @bob &area_{edge}:t0\n\n"))
                .collect();
            let batch = draft_forward::plan(&fixture, &draft).expect("plans");
            assert_eq!(batch.graph_builds, edges, "one check for each edge");
            let staged = draft_forward::staged_map(&batch, &fixture);
            let mut unstaged = 0;
            for (note, count) in &batch.graph_scan_counts {
                if !staged.contains_key(&note.display().to_string()) {
                    assert_eq!(*count, 1, "{} ({edges} edges)", note.display());
                    unstaged += 1;
                }
            }
            // The other areas, home, and the day note.
            assert_eq!(unstaged, notes - edges + 2);
            scanned.push((notes, edges, unstaged + edges));
        }
    }
    assert_eq!(
        scanned,
        [(12, 2, 14), (12, 8, 14), (48, 2, 50), (48, 8, 50)],
        "scans grow with the notes, not with the edges"
    );
}
