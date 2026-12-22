//! Forward draft edges (`&^id` / `*^id` and the `~` / `~~` forms):
//! Pass 2 writes them against staged identities, deferred `:id`
//! Pomodoro links settle through §13.5, and every 3-node directed-edge
//! subset matches its all-backward explicit-locator control.

use super::note_stamp_gate::request;
use super::*;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::PathBuf;

const NOW: &str = "2026-12-21 10:00:00";

const NODES: [(&str, &str); 3] =
    [("Alpha", "a"), ("Beta", "b"), ("Gamma", "c")];
/// `(dependent, prerequisite)` pairs among the three labeled nodes.
const PAIRS: [(usize, usize); 6] =
    [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];

pub(super) struct Fixture {
    _temp: tempfile::TempDir,
    pub(super) vault: PathBuf,
    pub(super) config: PathBuf,
    pub(super) day: PathBuf,
}

pub(super) fn fixture() -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(&vault).expect("vault");
    std::fs::write(vault.join("bob.md"), "# Bob\n").expect("bob note");
    let day = vault.join("day.md");
    std::fs::write(&day, "## Pomodoros\n- [ ] (1000-1030) Work\n")
        .expect("day");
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
        day,
    }
}

pub(super) fn plan(
    fixture: &Fixture,
    raw_text: &str,
) -> Result<PlannedCaptureBatch, CaptureError> {
    plan_request(fixture, &request(&fixture.vault, raw_text))
}

pub(super) fn plan_request(
    fixture: &Fixture,
    request: &CaptureRequest,
) -> Result<PlannedCaptureBatch, CaptureError> {
    let _env = test_env(fixture);
    let _scope = super::super::request_context::RequestScope::enter();
    plan_capture_batch(request, None)
}

/// Fixed clock, config, and day note, for as long as the guard lives.
pub(super) fn test_env(fixture: &Fixture) -> crate::native::env::TestEnvGuard {
    crate::native::env::TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(fixture.config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
        ("BOB_DAY_FILE", Some(fixture.day.as_os_str())),
    ])
}

pub(super) fn staged_map(
    batch: &PlannedCaptureBatch,
    fixture: &Fixture,
) -> BTreeMap<String, String> {
    batch
        .text_files
        .iter()
        .map(|file| {
            let relative = file
                .target
                .strip_prefix(&fixture.vault)
                .unwrap_or(&file.target);
            (
                relative.display().to_string().replace('\\', "/"),
                file.updated_target.clone(),
            )
        })
        .collect()
}

fn staged_bob(batch: &PlannedCaptureBatch, fixture: &Fixture) -> String {
    staged_map(batch, fixture)
        .get("bob.md")
        .cloned()
        .expect("bob.md is staged")
}

fn staged_day(batch: &PlannedCaptureBatch, fixture: &Fixture) -> String {
    staged_map(batch, fixture)
        .get("day.md")
        .cloned()
        .unwrap_or_else(|| {
            std::fs::read_to_string(&fixture.day).expect("read day")
        })
}

fn assert_oracle(draft: &str, control: &str) {
    let fixture = fixture();
    let staged_draft =
        staged_map(&plan(&fixture, draft).expect("plan draft"), &fixture);
    let staged_control =
        staged_map(&plan(&fixture, control).expect("plan control"), &fixture);
    assert_eq!(
        staged_draft, staged_control,
        "draft spelling must stage byte-identical files to its explicit-locator control\ndraft:\n{draft}\ncontrol:\n{control}"
    );
}

fn line_with_mods(item: usize, mods: &[String]) -> String {
    let (title, id) = NODES[item];
    if mods.is_empty() {
        format!("- {title} ^{id}")
    } else {
        format!("- {title} ^{id} {}", mods.join(" "))
    }
}

fn draft_from_mods(mods: [Vec<String>; 3]) -> String {
    format!(
        "@bob\n{}\n{}\n{}",
        line_with_mods(0, &mods[0]),
        line_with_mods(1, &mods[1]),
        line_with_mods(2, &mods[2]),
    )
}

pub(super) fn edges_for_mask(mask: u8) -> Vec<(usize, usize)> {
    PAIRS
        .iter()
        .enumerate()
        .filter_map(|(index, pair)| ((mask >> index) & 1 == 1).then_some(*pair))
        .collect()
}

pub(super) fn graph_is_cyclic(edges: &[(usize, usize)]) -> bool {
    let mut adj = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        adj[dependent].push(prerequisite);
    }
    fn dfs(node: usize, adj: &[Vec<usize>; 3], color: &mut [u8; 3]) -> bool {
        color[node] = 1;
        for &next in &adj[node] {
            if color[next] == 1 {
                return true;
            }
            if color[next] == 0 && dfs(next, adj, color) {
                return true;
            }
        }
        color[node] = 2;
        false
    }
    let mut color = [0u8; 3];
    (0..3).any(|node| color[node] == 0 && dfs(node, &adj, &mut color))
}

fn control_mods(edges: &[(usize, usize)]) -> [Vec<String>; 3] {
    let mut mods = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        if dependent > prerequisite {
            mods[dependent].push(format!("&bob:{}", NODES[prerequisite].1));
        } else {
            mods[prerequisite].push(format!("*bob:{}", NODES[dependent].1));
        }
    }
    mods
}

fn all_ampersand_mods(edges: &[(usize, usize)]) -> [Vec<String>; 3] {
    let mut mods = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        mods[dependent].push(format!("&^{}", NODES[prerequisite].1));
    }
    mods
}

fn all_star_mods(edges: &[(usize, usize)]) -> [Vec<String>; 3] {
    let mut mods = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        mods[prerequisite].push(format!("*^{}", NODES[dependent].1));
    }
    mods
}

fn later_item_caret_mods(edges: &[(usize, usize)]) -> [Vec<String>; 3] {
    let mut mods = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        if dependent > prerequisite {
            mods[dependent].push(format!("&^{}", NODES[prerequisite].1));
        } else {
            mods[prerequisite].push(format!("*^{}", NODES[dependent].1));
        }
    }
    mods
}

fn later_item_dash_mods(edges: &[(usize, usize)]) -> [Vec<String>; 3] {
    let mut mods = [Vec::new(), Vec::new(), Vec::new()];
    for &(dependent, prerequisite) in edges {
        if dependent == prerequisite + 1 {
            mods[dependent].push("&-".to_string());
        } else if prerequisite == dependent + 1 {
            mods[prerequisite].push("*-".to_string());
        } else if dependent > prerequisite {
            mods[dependent].push(format!("&^{}", NODES[prerequisite].1));
        } else {
            mods[prerequisite].push(format!("*^{}", NODES[dependent].1));
        }
    }
    mods
}

/// All-`*` puts earlier prereqs on Pass 2 (`*` on the earlier item) and
/// later prereqs on Pass 1 (`*` on the later item). When one dependent
/// has both, Depends-On order is the reverse of the all-backward
/// control, which writes earlier prereqs first. Later-item and all-`&`
/// spellings still prove byte-identity for those graphs.
fn all_star_splits_pass_order(edges: &[(usize, usize)]) -> bool {
    let mut has_earlier = [false; 3];
    let mut has_later = [false; 3];
    for &(dependent, prerequisite) in edges {
        if prerequisite < dependent {
            has_earlier[dependent] = true;
        } else if prerequisite > dependent {
            has_later[dependent] = true;
        }
    }
    (0..3).any(|node| has_earlier[node] && has_later[node])
}

fn depends_on_sets(text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let Some(id_at) = line.find("[id:: ") else {
            continue;
        };
        let id = line[id_at + 6..]
            .split(']')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if id.is_empty() {
            continue;
        }
        let deps = line
            .find("[dependsOn:: ")
            .map(|dep_at| {
                line[dep_at + 13..]
                    .split(']')
                    .next()
                    .unwrap_or("")
                    .split(',')
                    .map(|part| part.trim().to_string())
                    .filter(|part| !part.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        map.insert(id, deps);
    }
    map
}

#[test]
fn forward_anchor_matches_explicit_locators() {
    assert_oracle(
        "@bob\n- Ship &^impl\n- Implement ^impl",
        "@bob\n- Ship ^ship\n- Implement ^impl *bob:ship",
    );
}

#[test]
fn forward_star_matches_explicit_locators() {
    assert_oracle(
        "@bob\n- Blocker *^later\n- Later ^later",
        "@bob\n- Blocker ^blocker\n- Later ^later &bob:blocker",
    );
}

#[test]
fn forward_relations_match_explicit_locators() {
    assert_oracle(
        "@bob\n- Alpha ~^beta\n- Beta ^beta",
        "@bob\n- Alpha ^alpha\n- Beta ^beta ~~bob:alpha",
    );
    assert_oracle(
        "@bob\n- Alpha ~~^beta\n- Beta ^beta",
        "@bob\n- Alpha ^alpha\n- Beta ^beta ~bob:alpha",
    );
}

#[test]
fn forward_edges_mark_in_draft_summaries() {
    let fixture = fixture();
    let batch = plan(&fixture, "@bob\n- Ship &^impl\n- Implement ^impl")
        .expect("plan forward");
    let prereq = &batch.items[0]
        .result
        .dependency_update
        .as_ref()
        .expect("dependency update")
        .prerequisites;
    assert_eq!(prereq.len(), 1);
    assert!(prereq[0].in_draft);
    assert_eq!(prereq[0].draft_item, Some(1));
}

#[test]
fn forward_colon_id_stays_unlinked() {
    let fixture = fixture();
    let batch = plan(
        &fixture,
        "@bob\n- Next work :next &^ready\n- Ready work ^ready",
    )
    .expect("plan forward-blocked :id");
    let next = batch
        .items
        .iter()
        .find(|item| item.result.block_id.as_deref() == Some("next"))
        .expect(":next item");
    let guard = next.result.link_guard.as_ref().expect("link_guard");
    assert!(
        guard
            .reasons
            .iter()
            .any(|reason| reason == "local_dependency"),
        "{guard:?}"
    );
    assert!(
        next.result.pomodoro_link_destination.is_none(),
        "forward-blocked :id must not write a Task Link"
    );
    let day = staged_day(&batch, &fixture);
    assert!(
        !day.contains("[[bob#^next]]"),
        "forward-blocked :id must not land in the Pomodoro:\n{day}"
    );
    assert!(
        day.contains("Work"),
        "the Pomodoro entry must remain:\n{day}"
    );
    let bob = staged_bob(&batch, &fixture);
    assert!(
        bob.contains("- [*] #task Ready work"),
        "the Ready prerequisite rises to Next:\n{bob}"
    );
    assert!(
        bob.contains("- [?] #task Next work"),
        "the :id dependent is Blocked:\n{bob}"
    );
}

#[test]
fn forward_star_onto_later_colon_id() {
    let fixture = fixture();
    let batch = plan(&fixture, "@bob\n- Blocker *^next\n- Next work :next")
        .expect("plan forward * onto :id");
    let next = batch
        .items
        .iter()
        .find(|item| item.result.block_id.as_deref() == Some("next"))
        .expect(":next item");
    let guard = next.result.link_guard.as_ref().expect("link_guard");
    assert!(
        guard
            .reasons
            .iter()
            .any(|reason| reason == "local_dependency"),
        "{guard:?}"
    );
    assert!(next.result.pomodoro_link_destination.is_none());
    let day = staged_day(&batch, &fixture);
    assert!(
        !day.contains("[[bob#^next]]"),
        "forward * onto :id must not land a Task Link:\n{day}"
    );
    let bob = staged_bob(&batch, &fixture);
    assert!(
        bob.contains("DEPENDS ON"),
        "the :id dependent carries the edge:\n{bob}"
    );
}

#[test]
fn three_node_directed_edge_oracle() {
    let mut acyclic = 0usize;
    let mut cyclic = 0usize;
    for mask in 0..64u8 {
        let edges = edges_for_mask(mask);
        let cyclic_graph = graph_is_cyclic(&edges);
        if cyclic_graph {
            cyclic += 1;
        } else {
            acyclic += 1;
        }
        let control = draft_from_mods(control_mods(&edges));
        let spellings = [
            ("later-item ^id", later_item_caret_mods(&edges)),
            ("all & ^id", all_ampersand_mods(&edges)),
            ("all * ^id", all_star_mods(&edges)),
            ("later-item -", later_item_dash_mods(&edges)),
        ];
        if cyclic_graph {
            for (name, mods) in spellings {
                let draft = draft_from_mods(mods);
                let fixture = fixture();
                match plan(&fixture, &draft) {
                    Ok(_) => panic!(
                        "cyclic graph {mask:#08b} ({name}) must refuse\n{draft}"
                    ),
                    Err(error) => {
                        let code = error.code.as_deref();
                        assert!(
                            code == Some("local_dependency_cycle")
                                || code == Some("local_ref_self"),
                            "cyclic graph {mask:#08b} ({name}): {error:?}\n{draft}"
                        );
                    }
                }
            }
            continue;
        }
        let control_fixture = fixture();
        let staged_control = staged_map(
            &plan(&control_fixture, &control).unwrap_or_else(|error| {
                panic!(
                    "acyclic control {mask:#08b} must plan: {error:?}\n{control}"
                )
            }),
            &control_fixture,
        );
        for (name, mods) in spellings {
            let draft = draft_from_mods(mods);
            let fixture = fixture();
            let staged_draft = staged_map(
                &plan(&fixture, &draft).unwrap_or_else(|error| {
                    panic!(
                        "acyclic graph {mask:#08b} ({name}) must plan: {error:?}\n{draft}"
                    )
                }),
                &fixture,
            );
            if name == "all * ^id" && all_star_splits_pass_order(&edges) {
                let draft_bob =
                    staged_draft.get("bob.md").expect("draft bob.md");
                let control_bob =
                    staged_control.get("bob.md").expect("control bob.md");
                assert_eq!(
                    depends_on_sets(draft_bob),
                    depends_on_sets(control_bob),
                    "acyclic graph {mask:#08b} ({name}) must keep the same Depends-On sets\ndraft:\n{draft}\ncontrol:\n{control}\ndraft bob:\n{draft_bob}\ncontrol bob:\n{control_bob}"
                );
                continue;
            }
            assert_eq!(
                staged_draft, staged_control,
                "acyclic graph {mask:#08b} ({name}) must match control\ndraft:\n{draft}\ncontrol:\n{control}"
            );
        }
    }
    assert_eq!(
        acyclic, 25,
        "3 labeled nodes have 25 acyclic directed graphs"
    );
    assert_eq!(cyclic, 39, "3 labeled nodes have 39 cyclic directed graphs");
}
