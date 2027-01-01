use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    list_task_move_destinations, load_vault_snapshot, movable_roots,
    plan_task_move_with, IdCollisionPolicy, MovePlacement, MoveRequest,
    MoveSelector, PlanError, VaultSnapshot,
};
use crate::native::config::{
    parse_plan_config,
    relations::{merge_hold_keys, parse_relations_config, RelationsConfig},
    PlanConfig,
};

/// Plan without any config, so no test reads the developer's own.
fn plan_with_defaults(
    snapshot: &VaultSnapshot,
    request: &MoveRequest,
) -> Result<super::MovePlan, PlanError> {
    let merge_keys = merge_hold_keys(&RelationsConfig::default());
    plan_task_move_with(snapshot, request, &PlanConfig::default(), &merge_keys)
}

fn snap(notes: &[(&str, &str)]) -> VaultSnapshot {
    VaultSnapshot::from_notes(
        notes.iter().map(|(path, contents)| {
            (PathBuf::from(path), (*contents).to_string())
        }),
    )
}

fn area(body: &str) -> String {
    format!("---\ntype: [[area]]\n---\n{body}")
}

fn project(status: &str, body: &str) -> String {
    format!("---\ntype: [[project]]\nstatus: {status}\n---\n{body}")
}

fn quoted_project(status: &str, body: &str) -> String {
    format!("---\ntype: \"[[project]]\"\nstatus: {status}\n---\n{body}")
}

fn request(
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> MoveRequest {
    MoveRequest {
        source: source.to_string(),
        dest: dest.to_string(),
        selectors,
        allow_closed: false,
        placement: MovePlacement::Append,
        id_collision: IdCollisionPolicy::Rename,
        restore: false,
        reopen: false,
    }
}

fn plan(
    notes: &[(&str, &str)],
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> super::MovePlan {
    plan_with_defaults(&snap(notes), &request(source, dest, selectors))
        .unwrap_or_else(|error| panic!("plan failed: {error}"))
}

fn plan_err(
    notes: &[(&str, &str)],
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> PlanError {
    plan_with_defaults(&snap(notes), &request(source, dest, selectors))
        .expect_err("plan should fail")
}

fn post<'a>(plan: &'a super::MovePlan, path: &str) -> &'a str {
    plan.postimages
        .get(Path::new(path))
        .map(String::as_str)
        .unwrap_or_else(|| panic!("missing postimage {path}"))
}

fn block(id: &str) -> MoveSelector {
    MoveSelector::Block(id.to_string())
}

fn restore_request(
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> MoveRequest {
    MoveRequest {
        source: source.to_string(),
        dest: dest.to_string(),
        selectors,
        allow_closed: true,
        placement: MovePlacement::Append,
        id_collision: IdCollisionPolicy::Rename,
        restore: true,
        reopen: false,
    }
}

fn restore_plan(
    notes: &[(&str, &str)],
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> super::MovePlan {
    plan_with_defaults(&snap(notes), &restore_request(source, dest, selectors))
        .unwrap_or_else(|error| panic!("restore plan failed: {error}"))
}

fn restore_plan_err(
    notes: &[(&str, &str)],
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> PlanError {
    plan_with_defaults(&snap(notes), &restore_request(source, dest, selectors))
        .expect_err("restore plan should fail")
}

fn paired_source() -> String {
    "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n## Tasks\n"
        .to_string()
}

fn paired_archive(body: &str) -> String {
    format!("---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n{body}")
}

fn contains(text: &str) -> MoveSelector {
    MoveSelector::Match(text.to_string())
}

#[test]
fn destination_list_matches_move_rules_and_excludes_inboxes() {
    // IR8: destination rows share task-move kind/status/blocked rules, resolve
    // parents, and omit inboxes plus excluded folders.
    let snapshot = snap(&[
        ("inbox.md", "# Inbox\n"),
        (
            "areas/mac_inbox.md",
            "---\ntype: [[area]]\nparent: [[inbox]]\n---\n",
        ),
        ("areas/parent.md", &area("")),
        (
            "areas/nested.md",
            "---\ntype: [[area]]\nparent: [[areas/parent]]\n---\n",
        ),
        (
            "projects/wip.md",
            &project("wip", "## Tasks\n- [ ] #task work ^work\n"),
        ),
        (
            "projects/closed.md",
            &project("wip", "- [-] #task Criteria ^prj\n\n## Tasks\n"),
        ),
        (
            "projects/waiting.md",
            &project("waiting", "## Tasks\n- [ ] #task wait ^wait\n"),
        ),
        ("projects/done.md", &project("done", "## Tasks\n")),
        ("projects/other.md", &project("blocked", "## Tasks\n")),
        ("done/archive.md", &area("")),
        ("_templates/template.md", &area("")),
        ("_conflicts/conflict.md", &area("")),
        (
            "areas/blocked.md",
            &area("- [?] #task Project root #prj_is_blocked ^prj\n"),
        ),
    ]);

    let destinations = list_task_move_destinations(&snapshot);
    let paths: Vec<_> = destinations
        .iter()
        .map(|destination| destination.relative_path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "areas/blocked.md",
            "areas/nested.md",
            "areas/parent.md",
            "projects/waiting.md",
            "projects/wip.md",
        ]
    );
    let blocked = destinations
        .iter()
        .find(|destination| destination.relative_path == "areas/blocked.md")
        .expect("blocked destination");
    assert!(blocked.blocked);
    assert_eq!(blocked.kind, "area");
    assert_eq!(blocked.status, None);
    let nested = destinations
        .iter()
        .find(|destination| destination.relative_path == "areas/nested.md")
        .expect("nested destination");
    assert_eq!(nested.parent.as_deref(), Some("parent"));
    let waiting = destinations
        .iter()
        .find(|destination| destination.relative_path == "projects/waiting.md")
        .expect("waiting project");
    assert_eq!(waiting.status.as_deref(), Some("waiting"));
    assert!(!waiting.blocked);
}

#[test]
fn moves_each_open_checkbox_via_block_and_match_selectors() {
    let source = area(
        "
# Inbox

## Tasks

- [ ] #task Ready item [fresh:: 2026-10-01] [keeps:: 2] ^ready
- [*] #task Next item [priority:: high] ^next
- [/] #task Pending item [unblocked:: 2026-10-18] ^pending
- [?] #task Blocked item [scheduled:: 2026-11-01] ^blocked
",
    );
    let dest = area(
        "
# Dest

## Tasks

- [ ] #task Stay ^stay
",
    );
    let result = plan(
        &[("inbox.md", &source), ("dest.md", &dest)],
        "inbox",
        "dest",
        vec![
            block("blocked"),
            contains("Pending item"),
            block("ready"),
            contains("Next item"),
            block("ready"),
        ],
    );
    assert_eq!(result.moves.len(), 4);
    assert_eq!(
        result
            .moves
            .iter()
            .map(|moved| moved.title.as_str())
            .collect::<Vec<_>>(),
        ["Ready item", "Next item", "Pending item", "Blocked item"]
    );
    let dest_post = post(&result, "dest.md");
    let ready_at = dest_post.find("- [ ] #task Ready item").unwrap();
    let next_at = dest_post.find("- [*] #task Next item").unwrap();
    let pending_at = dest_post.find("- [/] #task Pending item").unwrap();
    let blocked_at = dest_post.find("- [?] #task Blocked item").unwrap();
    assert!(
        ready_at < next_at && next_at < pending_at && pending_at < blocked_at
    );
    assert!(dest_post.contains("[fresh:: 2026-10-01]"));
    assert!(dest_post.contains("[keeps:: 2]"));
    assert!(dest_post.contains("[priority:: high]"));
    assert!(dest_post.contains("[unblocked:: 2026-10-18]"));
    assert!(dest_post.contains("[scheduled:: 2026-11-01]"));
    let source_post = post(&result, "inbox.md");
    assert!(!source_post.contains("Ready item"));
    assert!(!source_post.contains("Next item"));
}

#[test]
fn signed_exact_move_keeps_nested_task_recipes_on_their_owners() {
    let recipe_block = concat!(
        "- [ ] #task Parent #agent ^parent\n",
        "  ```sase\n",
        "  +demo %m:@xlarge #plan  \n",
        "  - [ ] #task apparent #agent ^recipe-id\n",
        "  [[source#^recipe-id]]\n",
        "  ```\n",
        "  - [ ] #task Nested #agent ^nested\n",
        "    ```sase\n",
        "    nested payload\t \n",
        "    ```\n",
    );
    let source_before = area(recipe_block);
    let destination_before = area("- [ ] #task Existing ^recipe-id\n");
    let moved = plan(
        &[
            ("source.md", &source_before),
            ("dest.md", &destination_before),
        ],
        "source.md",
        "dest.md",
        vec![block("parent")],
    );
    let source_after = post(&moved, "source.md");
    let destination_after = post(&moved, "dest.md");

    assert!(!source_after.contains("#task Parent #agent"));
    assert!(destination_after.contains(recipe_block));
    assert!(destination_after.contains("^recipe-id"));
    assert!(!destination_after.contains("^recipe-id-1"));
    crate::native::agent_tags::refuse_added_when(
        [
            (source_before.as_str(), source_after),
            (destination_before.as_str(), destination_after),
        ],
        || true,
    )
    .expect("a signed move of the exact task and recipe is allowed");
}

#[test]
fn match_selects_anchorless_task_without_minting_identity() {
    let source = area(
        "
## Tasks

- [ ] #task No anchor yet
",
    );
    let dest = area(
        "
## Tasks
",
    );
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![contains("No anchor yet")],
    );
    assert_eq!(result.moves[0].old_block_id, None);
    assert_eq!(result.moves[0].new_block_id, None);
    assert_eq!(result.moves[0].old_dependency_id, None);
    assert!(!post(&result, "dest.md").contains("[id::"));
    assert!(!post(&result, "dest.md").contains("^"));
}

#[test]
fn mixed_out_of_order_selectors_dedup_and_keep_source_order() {
    let source = area(
        "
## Tasks

- [ ] #task Alpha ^a
- [ ] #task Bravo ^b
- [ ] #task Charlie ^c
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src.md",
        "dest.md",
        vec![block("c"), contains("Alpha"), block("a"), block("b")],
    );
    assert_eq!(
        result
            .moves
            .iter()
            .map(|moved| moved.old_block_id.as_deref())
            .collect::<Vec<_>>(),
        [Some("a"), Some("b"), Some("c")]
    );
}

#[test]
fn zero_and_ambiguous_matches_list_candidates() {
    let source = area(
        "
## Tasks

- [ ] #task Alpha ^a
- [ ] #task Alpha copy ^b
",
    );
    let dest = area("\n## Tasks\n");
    let notes = [("src.md", source.as_str()), ("dest.md", dest.as_str())];
    match plan_err(&notes, "src", "dest", vec![contains("Nope")]) {
        PlanError::SelectorZero { candidates, .. } => {
            assert_eq!(candidates.len(), 2);
            assert_eq!(candidates[0].line, 7);
            assert_eq!(candidates[0].title, "Alpha");
            assert_eq!(candidates[0].block_id.as_deref(), Some("a"));
        }
        other => panic!("expected zero match, got {other}"),
    }
    match plan_err(&notes, "src", "dest", vec![contains("Alpha")]) {
        PlanError::SelectorAmbiguous { candidates, .. } => {
            assert_eq!(candidates.len(), 2);
        }
        other => panic!("expected ambiguous match, got {other}"),
    }
}

#[test]
fn refuses_closed_nested_prj_and_duplicate_source_anchors() {
    let source = area(
        "
## Tasks

- [x] #task Done ^done
- [ ] #task Parent ^parent
  - [ ] #task Nested ^nested
- [ ] #task Project ^prj
- [ ] #task Dup one ^dup
- [ ] #task Dup two ^dup
",
    );
    let dest = area("\n## Tasks\n");
    let notes = [("src.md", source.as_str()), ("dest.md", dest.as_str())];
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("done")]),
        PlanError::ClosedTask { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("nested")]),
        PlanError::NestedTask { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("prj")]),
        PlanError::ProjectTask { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("dup")]),
        PlanError::SelectorAmbiguous { .. }
    ));

    let duplicate_heading = area(
        "
## Tasks

- [ ] #task Unique title ^shared

Paragraph ^shared
",
    );
    let notes = [
        ("src.md", duplicate_heading.as_str()),
        ("dest.md", dest.as_str()),
    ];
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![contains("Unique title")]),
        PlanError::AmbiguousIdentity { .. }
    ));
}

#[test]
fn fenced_and_frontmatter_task_text_is_not_selectable() {
    let source = area(
        "---
type: [[area]]
taskish: \"- [ ] #task Hidden ^hid\"
---

## Tasks

```
- [ ] #task Fenced ^fenced
```

- [ ] #task Real ^real
",
    );
    let dest = area("\n## Tasks\n");
    let notes = [("src.md", source.as_str()), ("dest.md", dest.as_str())];
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("fenced")]),
        PlanError::NotATask { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![contains("Hidden")]),
        PlanError::SelectorZero { .. }
    ));
    let result = plan(&notes, "src", "dest", vec![block("real")]);
    assert_eq!(result.moves[0].title, "Real");
}

#[test]
fn inserts_into_ungrouped_and_grouped_intake_and_creates_area_tasks() {
    let source = area(
        "
## Tasks

- [ ] #task Move me ^m
  child stays
",
    );
    let grouped = area(
        "
## Tasks

- [ ] #task Intake ^i

### Ready

- [ ] #task Grouped ^g
",
    );
    let ungrouped = area(
        "
## Tasks

- [ ] #task Existing ^e

## Notes

notes
",
    );
    let bare_area = area("# Bare\n");
    let notes = [
        ("src.md", source.as_str()),
        ("grouped.md", grouped.as_str()),
        ("ungrouped.md", ungrouped.as_str()),
        ("bare.md", bare_area.as_str()),
    ];
    let grouped_plan = plan(&notes, "src", "grouped", vec![block("m")]);
    let grouped_post = post(&grouped_plan, "grouped.md");
    let moved_at = grouped_post.find("- [ ] #task Move me ^m").unwrap();
    let ready_at = grouped_post.find("### Ready").unwrap();
    let grouped_at = grouped_post.find("- [ ] #task Grouped ^g").unwrap();
    assert!(moved_at < ready_at && ready_at < grouped_at);
    assert!(grouped_post.contains("  child stays"));

    let source = area(
        "
## Tasks

- [ ] #task Move me ^m
",
    );
    let notes = [
        ("src.md", source.as_str()),
        ("ungrouped.md", ungrouped.as_str()),
    ];
    let ungrouped_plan = plan(&notes, "src", "ungrouped", vec![block("m")]);
    let ungrouped_post = post(&ungrouped_plan, "ungrouped.md");
    let moved_at = ungrouped_post.find("- [ ] #task Move me ^m").unwrap();
    let notes_at = ungrouped_post.find("## Notes").unwrap();
    assert!(moved_at < notes_at);

    let source = area(
        "
## Tasks

- [ ] #task Move me ^m
",
    );
    let notes = [("src.md", source.as_str()), ("bare.md", bare_area.as_str())];
    let bare_plan = plan(&notes, "src", "bare", vec![block("m")]);
    let bare_post = post(&bare_plan, "bare.md");
    assert!(bare_post.contains("## Tasks"));
    assert!(bare_post.contains("- [ ] #task Move me ^m"));
}

#[test]
fn project_without_tasks_is_refused() {
    let source = area(
        "
## Tasks

- [ ] #task Move me ^m
",
    );
    let dest = project(
        "wip",
        "
- [ ] #task Criteria ^prj
",
    );
    let error = plan_err(
        &[("src.md", source.as_str()), ("prj.md", dest.as_str())],
        "src",
        "prj",
        vec![block("m")],
    );
    assert!(matches!(error, PlanError::ProjectWithoutTasks { .. }));
}

#[test]
fn collapses_source_removal_seams_and_preserves_crlf_and_eof() {
    let source = area(
        "## Tasks\r\n\r\n- [ ] #task Keep ^k\r\n\r\n- [ ] #task Move ^m\r\n\r\n- [ ] #task Tail ^t",
    );
    let dest = area("## Tasks\r\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("m")],
    );
    let source_post = post(&result, "src.md");
    assert!(source_post.contains("\r\n"));
    assert!(!source_post.contains("\r\n\r\n\r\n"));
    assert!(source_post.contains("- [ ] #task Keep ^k"));
    assert!(source_post.contains("- [ ] #task Tail ^t"));
    assert!(!source_post.contains("Move ^m"));
    assert!(!post(&result, "dest.md").ends_with("\r\n\r\n\r\n"));
}

#[test]
fn repairs_canonical_ids_and_preserves_absent_ids() {
    let source = area(
        "
## Tasks

- [ ] #task Has id [id:: src__a] ^a
  - ⛓️ **DEPENDS ON:** [[#^b]]
- [ ] #task No id ^b
- [ ] #task Other [dependsOn:: src__a, src__b] ^c
",
    );
    let dest = area(
        "
## Tasks
",
    );
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("a"), block("b")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("[id:: dest__a]"));
    assert!(!dest_post
        .lines()
        .any(|line| line.contains("No id") && line.contains("[id::")));
    let source_post = post(&result, "src.md");
    assert!(source_post.contains("[dependsOn:: dest__a, dest__b]"));
}

#[test]
fn refuses_non_canonical_id_fields() {
    let source = area(
        "
## Tasks

- [ ] #task Stale [id:: wrong] ^a
",
    );
    let dest = area("\n## Tasks\n");
    let error = plan_err(
        &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
        "src",
        "dest",
        vec![block("a")],
    );
    match error {
        PlanError::NonCanonicalId {
            found, expected, ..
        } => {
            assert_eq!(found, "wrong");
            assert_eq!(expected, "src__a");
        }
        other => panic!("expected non-canonical id, got {other}"),
    }
}

#[test]
fn moving_a_task_carries_reqs_and_repairs_same_note_stub_links() {
    let source = area(
        "
## Tasks

- [ ] #task Stay ^stay
- [ ] #task Move ^m
  - [ ] a requirement ^req
    - note of the req
  - [>] [[#^stay|Carried]]
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("m")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("- [ ] #task Move ^m"));
    assert!(dest_post.contains("- [ ] a requirement ^req"));
    assert!(dest_post.contains("note of the req"));
    assert!(dest_post.contains("[[src#^stay|Carried]]"));
    let source_post = post(&result, "src.md");
    assert!(source_post.contains("- [ ] #task Stay ^stay"));
    assert!(!source_post.contains("- [ ] #task Move"));
}

#[test]
fn repairs_every_required_link_form_across_note_kinds() {
    let source = area(
        "
## Tasks

- [ ] #task Stay ^stay
- [ ] #task Move ^x
  - ⛓️ **DEPENDS ON:** [[#^stay]]
  - see [[#^x]] and [[src#^x|alias]] and ![[src#^x]]
  - md [label](src.md#^x)
",
    );
    let dest = area(
        "
## Tasks

- [ ] #task Dest stay ^x
  - [[#^x]] stays dest-local
",
    );
    let daily = "- [[src#^x]]\n";
    let reference = "---\ntype: [[ref]]\n---\nBack [[src#^x]]\n";
    let archive =
        "---\nparent: \"[[src]]\"\ntype: \"[[done]]\"\n---\n- [[src#^x]]\n";
    let result = plan(
        &[
            ("src.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("dailies/2026-10-19.md", daily),
            ("ref/paper.md", reference),
            ("done/src_done.md", archive),
        ],
        "src",
        "dest",
        vec![block("x")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("[[src#^stay]]"));
    assert!(dest_post.contains("[[#^x-1]]"));
    assert!(dest_post.contains("[[dest#^x-1|alias]]"));
    assert!(dest_post.contains("![[dest#^x-1]]"));
    assert!(dest_post.contains("[label](dest.md#^x-1)"));
    assert!(dest_post.contains("[[#^x]] stays dest-local"));
    assert!(dest_post.contains("- [ ] #task Dest stay ^x"));
    assert!(dest_post.contains("- [ ] #task Move ^x-1"));
    let source_post = post(&result, "src.md");
    assert!(source_post.contains("- [ ] #task Stay ^stay"));
    assert!(!source_post.contains("- [ ] #task Move"));
    assert!(post(&result, "dailies/2026-10-19.md").contains("[[dest#^x-1]]"));
    assert!(post(&result, "ref/paper.md").contains("[[dest#^x-1]]"));
    assert!(post(&result, "done/src_done.md").contains("[[dest#^x-1]]"));
}

#[test]
fn pathless_stayed_and_co_moved_links_and_unresolved_links() {
    let source = area(
        "
## Tasks

- [ ] #task Stay ^stay
- [ ] #task Move ^m
  - ⛓️ **DEPENDS ON:** [[#^stay]] • [[#^m]] • [[#^ghost]]
  - 🪢 **LINKS:** [[#^stay]] • [[#^m]]
  - 🪢 **LINKED FROM:** [[#^stay]]
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("m")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("[[src#^stay]]"));
    assert!(dest_post.contains("[[#^m]]"));
    assert!(dest_post.contains("[[#^ghost]]"));
    assert!(dest_post.contains("- 🪢 **LINKS:** [[src#^stay]] • [[#^m]]"));
    assert!(dest_post.contains("- 🪢 **LINKED FROM:** [[src#^stay]]"));
}

#[test]
fn collision_chain_renames_incoming_x_without_stealing_x_minus_one() {
    let source = area(
        "
## Tasks

- [ ] #task Incoming x [id:: src__x] ^x
  - child ^kid
- [ ] #task Incoming x-1 [id:: src__x-1] ^x-1
",
    );
    let dest = area(
        "
## Tasks

- [ ] #task Existing x ^x
",
    );
    let elsewhere = "See [[src#^x]] and [[src#^kid]] and [[src#^x-1]]\n";
    let result = plan(
        &[
            ("src.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("links.md", elsewhere),
        ],
        "src",
        "dest",
        vec![block("x"), block("x-1")],
    );
    assert_eq!(result.renamed_block_ids.len(), 1);
    assert_eq!(result.renamed_block_ids[0].old_block_id, "x");
    assert_eq!(result.renamed_block_ids[0].new_block_id, "x-2");
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("- [ ] #task Existing x ^x"));
    assert!(dest_post.contains("- [ ] #task Incoming x [id:: dest__x-2] ^x-2"));
    assert!(
        dest_post.contains("- [ ] #task Incoming x-1 [id:: dest__x-1] ^x-1")
    );
    assert!(dest_post.contains("  - child ^kid"));
    let links = post(&result, "links.md");
    assert!(links.contains("[[dest#^x-2]]"));
    assert!(links.contains("[[dest#^kid]]"));
    assert!(links.contains("[[dest#^x-1]]"));
}

#[test]
fn ids_that_differ_only_in_case_collide() {
    let source =
        area("\n## Tasks\n\n- [ ] #task Incoming ^qa\n  - child ^Notes\n");
    let dest = area(
        "\n## Tasks\n\n- [ ] #task Existing ^QA\n  - child ^notes\n  - spare ^QA-1\n",
    );
    let result = plan(
        &[
            ("src.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("links.md", "See [[src#^qa]] and [[src#^Notes]]\n"),
        ],
        "src",
        "dest",
        vec![block("qa")],
    );
    let renames: Vec<_> = result
        .renamed_block_ids
        .iter()
        .map(|item| (item.old_block_id.as_str(), item.new_block_id.as_str()))
        .collect();
    assert_eq!(renames, [("qa", "qa-2"), ("Notes", "Notes-1")]);
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("Incoming ^qa-2\n  - child ^Notes-1\n"));
    assert_eq!(
        post(&result, "links.md"),
        "See [[dest#^qa-2]] and [[dest#^Notes-1]]\n"
    );
}

#[test]
fn nested_paths_encode_dependency_ids_and_leave_unresolved_links() {
    let source = area(
        "
## Tasks

- [ ] #task Nested [id:: projects__alpha__n] ^n
",
    );
    let dest = area("\n## Tasks\n");
    let dangling = "[[missing#^n]] and [[projects/alpha#^n]]\n";
    let result = plan(
        &[
            ("projects/alpha.md", source.as_str()),
            ("projects/beta.md", dest.as_str()),
            ("dangle.md", dangling),
        ],
        "projects/alpha",
        "projects/beta",
        vec![block("n")],
    );
    assert_eq!(
        result.moves[0].new_dependency_id.as_deref(),
        Some("projects__beta__n")
    );
    assert!(
        post(&result, "projects/beta.md").contains("[id:: projects__beta__n]")
    );
    assert!(post(&result, "dangle.md").contains("[[missing#^n]]"));
    assert!(post(&result, "dangle.md").contains("[[projects/beta#^n]]"));
}

#[test]
fn dest_prj_dependency_is_refused_and_blocked_dest_accepts_only_blocked_tasks()
{
    let source = area(
        "
## Tasks

- [ ] #task Ready ^r
  - ⛓️ **DEPENDS ON:** [[prj#^prj]]
- [?] #task Already blocked ^b
- [*] #task Next ^n
",
    );
    let blocked_prj = quoted_project(
        "wip",
        "
- [?] #task Criteria ^prj

## Tasks
",
    );
    let tagged_prj = project(
        "waiting",
        "
- [ ] #task Criteria #prj_is_blocked ^prj

## Tasks
",
    );
    let waiting_unblocked = project(
        "waiting",
        "
- [ ] #task Criteria ^prj

## Tasks
",
    );
    let notes_blocked = [
        ("src.md", source.as_str()),
        ("prj.md", blocked_prj.as_str()),
    ];
    assert!(matches!(
        plan_err(&notes_blocked, "src", "prj", vec![block("r")]),
        PlanError::DependsOnDestPrj { .. }
    ));
    assert!(matches!(
        plan_err(&notes_blocked, "src", "prj", vec![block("n")]),
        PlanError::DestBlocked { .. }
    ));
    let accepted = plan(&notes_blocked, "src", "prj", vec![block("b")]);
    assert!(accepted.needs_reconcile);
    assert!(
        post(&accepted, "prj.md").contains("- [?] #task Already blocked ^b")
    );

    let notes_tagged =
        [("src.md", source.as_str()), ("prj.md", tagged_prj.as_str())];
    assert!(matches!(
        plan_err(&notes_tagged, "src", "prj", vec![block("n")]),
        PlanError::DestBlocked { .. }
    ));

    let notes_waiting = [
        ("src.md", source.as_str()),
        ("prj.md", waiting_unblocked.as_str()),
    ];
    let waiting_plan = plan(&notes_waiting, "src", "prj", vec![block("n")]);
    assert!(!waiting_plan.needs_reconcile);
}

#[test]
fn carried_prj_is_blocked_tag_sets_reconcile_hint() {
    let source = area(
        "
## Tasks

- [?] #task Carried #prj_is_blocked ^c
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("c")],
    );
    assert!(result.needs_reconcile);
    assert!(post(&result, "dest.md").contains("#prj_is_blocked"));
}

#[test]
fn refuses_done_paths_same_note_and_missing_or_ambiguous_stems() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let dest = area("\n## Tasks\n");
    let notes = [
        ("src.md", source.as_str()),
        ("dest.md", dest.as_str()),
        ("done/src_done.md", "archive\n"),
        ("folder/dup.md", dest.as_str()),
        ("other/dup.md", dest.as_str()),
    ];
    assert!(matches!(
        plan_err(&notes, "done/src_done", "dest", vec![block("a")]),
        PlanError::ArchivePath { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "src", "src", vec![block("a")]),
        PlanError::SameSourceAndDest { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "missing", "dest", vec![block("a")]),
        PlanError::MissingNote { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "dup", "src", vec![block("a")]),
        PlanError::AmbiguousNote { .. }
    ));
    assert!(matches!(
        plan_err(&notes, "../escape", "dest", vec![block("a")]),
        PlanError::InvalidPath { .. }
    ));
}

#[test]
fn dest_must_be_area_or_wip_waiting_project() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let done_prj = project(
        "done",
        "
- [x] #task Criteria ^prj

## Tasks
",
    );
    let untyped = "# Note\n\n## Tasks\n";
    assert!(matches!(
        plan_err(
            &[("src.md", source.as_str()), ("prj.md", done_prj.as_str())],
            "src",
            "prj",
            vec![block("a")],
        ),
        PlanError::DestKind { .. }
    ));
    assert!(matches!(
        plan_err(
            &[("src.md", source.as_str()), ("note.md", untyped)],
            "src",
            "note",
            vec![block("a")],
        ),
        PlanError::DestKind { .. }
    ));
}

#[test]
fn dest_refuses_closed_prj_even_when_frontmatter_is_wip() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let closed_prj = project(
        "wip",
        "
- [-] #task Criteria ^prj

## Tasks
",
    );
    let error = plan_err(
        &[("src.md", source.as_str()), ("prj.md", closed_prj.as_str())],
        "src",
        "prj",
        vec![block("a")],
    );
    let PlanError::DestKind { detail, .. } = error else {
        panic!("expected a destination refusal, got {error}");
    };
    assert_eq!(detail, "project ^prj is closed; reopen the project first");

    let done = plan_err(
        &[
            ("src.md", source.as_str()),
            (
                "prj.md",
                &project(
                    "done",
                    "
- [x] #task Criteria ^prj

## Tasks
",
                ),
            ),
        ],
        "src",
        "prj",
        vec![block("a")],
    );
    let PlanError::DestKind { detail, .. } = done else {
        panic!("expected a destination refusal, got {done}");
    };
    assert!(detail.contains("reopen the project first"), "{detail}");
}

#[test]
fn display_errors_include_candidates_and_ctrl_shift_m_guidance() {
    let source = area(
        "
## Tasks

- [*] #task Next ^n
",
    );
    let dest = project(
        "wip",
        "
- [?] #task Criteria ^prj

## Tasks
",
    );
    let error = plan_err(
        &[("src.md", source.as_str()), ("prj.md", dest.as_str())],
        "src",
        "prj",
        vec![block("n")],
    );
    let text = error.to_string();
    assert!(text.contains("Ctrl+Shift+M"));
    assert!(text.contains("Next"));
}

#[test]
fn load_snapshot_includes_done_skips_excluded_dirs_and_fails_on_non_utf8() {
    let vault = TempDir::new("task-move-snapshot");
    write_file(&vault.path().join("ok.md"), "# hi\n");
    write_file(&vault.path().join("done/old.md"), "archive\n");
    write_file(&vault.path().join(".obsidian/skip.md"), "nope\n");
    write_file(&vault.path().join("_templates/skip.md"), "nope\n");
    let snapshot = load_vault_snapshot(vault.path()).expect("load");
    assert!(snapshot.notes.contains_key(Path::new("ok.md")));
    assert!(snapshot.notes.contains_key(Path::new("done/old.md")));
    assert!(!snapshot.notes.contains_key(Path::new(".obsidian/skip.md")));

    let bad = TempDir::new("task-move-non-utf8");
    fs::write(bad.path().join("bad.md"), [0xff, 0xfe]).unwrap();
    let error = load_vault_snapshot(bad.path()).expect_err("non-utf8");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "{}-{}-{}-{}",
            prefix,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

#[test]
fn explicit_root_filename_disambiguates_duplicate_stems() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let dest = area("\n## Tasks\n");
    let nested = area("\n## Tasks\n\n- [ ] #task Nested ^n\n");
    let notes = [
        ("source.md", source.as_str()),
        ("folder/source.md", nested.as_str()),
        ("dest.md", dest.as_str()),
    ];
    match plan_err(&notes, "source", "dest", vec![block("a")]) {
        PlanError::AmbiguousNote { candidates, .. } => {
            assert_eq!(
                candidates,
                [
                    PathBuf::from("folder/source.md"),
                    PathBuf::from("source.md")
                ]
            );
        }
        other => panic!("expected ambiguous stem, got {other}"),
    }
    let root = plan(&notes, "source.md", "dest", vec![block("a")]);
    assert_eq!(root.moves[0].source_path, PathBuf::from("source.md"));
    let nested_plan = plan(&notes, "folder/source", "dest", vec![block("n")]);
    assert_eq!(
        nested_plan.moves[0].source_path,
        PathBuf::from("folder/source.md")
    );
}

#[test]
fn missing_explicit_path_does_not_fall_back_to_basename() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let dest = area("\n## Tasks\n");
    let error = plan_err(
        &[("source.md", source.as_str()), ("dest.md", dest.as_str())],
        "missing/source",
        "dest",
        vec![block("a")],
    );
    assert!(matches!(error, PlanError::MissingNote { .. }), "{error}");
}

#[test]
fn case_variants_share_note_identity_for_refusal_and_repair() {
    let source = area(
        "
## Tasks

- [ ] #task Move ^x
  - ⛓️ **DEPENDS ON:** [[DEST#^prj]]
",
    );
    let dest = project(
        "wip",
        "
- [ ] #task Criteria ^prj

## Tasks
",
    );
    let notes = [("source.md", source.as_str()), ("dest.md", dest.as_str())];
    assert!(matches!(
        plan_err(&notes, "SOURCE", "DEST", vec![block("x")]),
        PlanError::DependsOnDestPrj { .. }
    ));

    let source = area(
        "
## Tasks

- [ ] #task Move ^x
",
    );
    let dest = area("\n## Tasks\n");
    let backlink = "See [[SOURCE#^x]].\n";
    let result = plan(
        &[
            ("source.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("links.md", backlink),
        ],
        "source",
        "dest",
        vec![block("x")],
    );
    assert!(post(&result, "links.md").contains("[[dest#^x]]"));
    assert!(!post(&result, "links.md").contains("[[SOURCE#^x]]"));
}

#[test]
fn intake_appends_after_prose_and_ignores_fenced_tasks_and_headings() {
    let source = area(
        "
## Tasks

- [ ] #task Incoming ^in
",
    );
    let dest = area(
        r#"
## Tasks

```markdown
- [ ] #task Example ^example
### Fenced group
```

keep this prose

### Ready

- [ ] #task Grouped ^g
"#,
    );
    let result = plan(
        &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
        "src",
        "dest",
        vec![block("in")],
    );
    let dest_post = post(&result, "dest.md");
    let fence_at = dest_post.find("```markdown").unwrap();
    let example_at = dest_post.find("- [ ] #task Example ^example").unwrap();
    let incoming_at = dest_post.find("- [ ] #task Incoming ^in").unwrap();
    let prose_at = dest_post.find("keep this prose").unwrap();
    let ready_at = dest_post.find("### Ready").unwrap();
    assert!(fence_at < example_at && example_at < incoming_at);
    assert!(prose_at < incoming_at && incoming_at < ready_at);
    let closing_fence = dest_post[fence_at + 3..]
        .find("```")
        .map(|offset| fence_at + 3 + offset)
        .unwrap();
    assert!(
        !dest_post[fence_at..closing_fence].contains("Incoming"),
        "incoming task landed inside the fence:\n{dest_post}"
    );
}

#[test]
fn intake_keeps_the_badge_strip_and_appends_after_it() {
    let source = area(
        "
## Tasks

- [ ] #task Incoming ^in
",
    );
    let dest = area(
        "
## Tasks
<!--bob:task-status-badges:v1-->
`⚪ 1 open` · `🔵 2 next/wip` · `🔴 0 blocked` · `🟢 3 done/canceled`

keep this prose

### Ready

- [ ] #task Grouped ^g
",
    );
    let result = plan(
        &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
        "src",
        "dest",
        vec![block("in")],
    );
    let dest_post = post(&result, "dest.md");
    let heading_at = dest_post.find("## Tasks").unwrap();
    let badge_at = dest_post.find("`⚪ 1 open`").unwrap();
    let prose_at = dest_post.find("keep this prose").unwrap();
    let incoming_at = dest_post.find("- [ ] #task Incoming ^in").unwrap();
    let ready_at = dest_post.find("### Ready").unwrap();
    assert!(heading_at < badge_at && badge_at < prose_at);
    assert!(prose_at < incoming_at && incoming_at < ready_at);
}

#[test]
fn dest_without_final_newline_keeps_original_ending_shape() {
    let source = area("\n## Tasks\n\n- [ ] #task Incoming ^in\n");
    let dest = "---\ntype: [[area]]\n---\n\n## Tasks";
    let result = plan(
        &[("src.md", source.as_str()), ("dest.md", dest)],
        "src",
        "dest",
        vec![block("in")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("- [ ] #task Incoming ^in"));
    assert!(dest_post.contains("## Tasks\n"));
    assert!(!dest_post.ends_with("\n\n\n"));
}

#[test]
fn fenced_examples_are_not_live_identities_or_rewritten_links() {
    let source = area(
        r#"
## Tasks

- [ ] #task Move ^x
  - see [[#^x]] and `[[src#^x]]`
  ```markdown
  - [ ] #task Example ^example
  - see [[src#^x]] and [label](src.md#^x)
  ```
"#,
    );
    let dest = area(
        r#"
## Tasks

```
- [ ] #task Dest example ^x
```
"#,
    );
    let elsewhere = "```\n[[src#^x]]\n```\n`[[src#^x]]`\n[[src#^x]]\n";
    let result = plan(
        &[
            ("src.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("links.md", elsewhere),
        ],
        "src",
        "dest",
        vec![block("x")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("- [ ] #task Move ^x"));
    assert!(dest_post.contains("[[#^x]]"));
    assert!(dest_post.contains("`[[src#^x]]`"));
    assert!(dest_post.contains("- [ ] #task Example ^example"));
    assert!(dest_post.contains("[[src#^x]]"));
    assert!(dest_post.contains("[label](src.md#^x)"));
    assert!(dest_post.contains("- [ ] #task Dest example ^x"));
    let links = post(&result, "links.md");
    assert!(links.contains("```\n[[src#^x]]\n```"));
    assert!(links.contains("`[[src#^x]]`"));
    assert!(links.contains("[[dest#^x]]"));
}

#[test]
fn encoded_identity_collision_is_refused_before_rewrite() {
    let source = area(
        "
## Tasks

- [ ] #task Nested [id:: a__b__x] ^x
",
    );
    let dest = area("\n## Tasks\n");
    let other = area(
        "
## Tasks

- [ ] #task Flat [id:: a__b__x] ^x
",
    );
    let error = plan_err(
        &[
            ("a/b.md", source.as_str()),
            ("dest.md", dest.as_str()),
            ("a__b.md", other.as_str()),
        ],
        "a/b",
        "dest",
        vec![block("x")],
    );
    assert!(
        matches!(error, PlanError::EncodedIdentityCollision { .. }),
        "{error}"
    );
}

#[test]
fn unrepresentable_destination_identity_is_refused() {
    let source = area(
        "
## Tasks

- [ ] #task Anchored [id:: source__x] ^x
",
    );
    let dest = area("\n## Tasks\n");
    let error = plan_err(
        &[
            ("source.md", source.as_str()),
            ("dest space.md", dest.as_str()),
        ],
        "source",
        "dest space",
        vec![block("x")],
    );
    assert!(
        matches!(error, PlanError::UnrepresentableIdentity { .. }),
        "{error}"
    );
}

#[test]
fn stale_second_id_field_is_refused() {
    let source = area(
        "
## Tasks

- [ ] #task Nested [id:: src__a] [id:: stale] ^a
  - [ ] #task Child [id:: src__kid] [id:: also-stale] ^kid
",
    );
    let dest = area("\n## Tasks\n");
    let error = plan_err(
        &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
        "src",
        "dest",
        vec![block("a")],
    );
    match error {
        PlanError::NonCanonicalId { found, .. } => {
            assert!(found == "stale" || found == "also-stale", "{found}");
        }
        other => panic!("expected non-canonical second id, got {other}"),
    }
}

#[test]
fn nested_child_anchors_and_co_move_links_keep_review_fields() {
    let source = area(
        "
## Tasks

- [ ] #task Parent [id:: src__p] [fresh:: 2026-10-01] [keeps:: 3] [unblocked:: 2026-10-02] ^p
  - ⛓️ **DEPENDS ON:** [[#^c]]
  - [ ] #task Child [id:: src__c] ^c
- [ ] #task Other [dependsOn:: src__p, src__c] ^o
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
        "src",
        "dest",
        vec![block("p")],
    );
    let dest_post = post(&result, "dest.md");
    assert!(dest_post.contains("[id:: dest__p]"));
    assert!(dest_post.contains("[id:: dest__c]"));
    assert!(dest_post.contains("[[#^c]]"));
    assert!(dest_post.contains("[fresh:: 2026-10-01]"));
    assert!(dest_post.contains("[keeps:: 3]"));
    assert!(dest_post.contains("[unblocked:: 2026-10-02]"));
    assert!(post(&result, "src.md").contains("[dependsOn:: dest__p, dest__c]"));
}

#[test]
fn no_selectors_is_an_error() {
    let source = area("\n## Tasks\n\n- [ ] #task A ^a\n");
    let dest = area("\n## Tasks\n");
    assert!(matches!(
        plan_err(
            &[("src.md", source.as_str()), ("dest.md", dest.as_str())],
            "src",
            "dest",
            vec![],
        ),
        PlanError::NoSelectors
    ));
}

#[test]
fn closed_selection_refused_without_option_and_moves_with_it() {
    let source = area("\n## Tasks\n\n- [x] #task Done ^done\n");
    let dest = area("\n## Tasks\n");
    let notes = [("src.md", source.as_str()), ("dest.md", dest.as_str())];
    // The `bob task move` CLI builds requests with `allow_closed: false`,
    // so closed tasks keep refusing exactly as before.
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![block("done")]),
        PlanError::ClosedTask { .. }
    ));
    let mut routed = request("src", "dest", vec![block("done")]);
    routed.allow_closed = true;
    let result = plan_with_defaults(&snap(&notes), &routed)
        .unwrap_or_else(|error| panic!("closed plan failed: {error}"));
    assert!(post(&result, "dest.md").contains("- [x] #task Done ^done"));
    assert!(!post(&result, "src.md").contains("^done"));
}

#[test]
fn line_selector_moves_only_the_exact_line() {
    let source =
        area("\n## Tasks\n\n- [ ] #task Duplicate\n- [ ] #task Duplicate\n");
    let dest = area("\n## Tasks\n");
    let notes = [("src.md", source.as_str()), ("dest.md", dest.as_str())];
    // A fuzzy text match would be ambiguous; the exact line is not.
    assert!(matches!(
        plan_err(&notes, "src", "dest", vec![contains("Duplicate")]),
        PlanError::SelectorAmbiguous { .. }
    ));
    let result = plan(&notes, "src", "dest", vec![MoveSelector::Line(7)]);
    assert!(post(&result, "dest.md").contains("- [ ] #task Duplicate\n"));
    assert_eq!(
        post(&result, "src.md")
            .matches("- [ ] #task Duplicate")
            .count(),
        1
    );
    // A line selector naming a non-task row reports the 1-based line.
    let error = plan_err(&notes, "src", "dest", vec![MoveSelector::Line(0)]);
    assert!(matches!(
        error,
        PlanError::SelectorZero { ref selector, .. }
        if selector.to_string() == "line 1"
    ));
}

#[test]
fn source_pathless_backlink_to_moved_task_gains_destination_path() {
    let source = area(
        "
## Tasks

- [ ] #task Stay
  - see [[#^m]]
- [ ] #task Move ^m
",
    );
    let dest = area("\n## Tasks\n");
    let result = plan(
        &[("src.md", &source), ("dest.md", &dest)],
        "src",
        "dest",
        vec![block("m")],
    );
    assert!(post(&result, "src.md").contains("[[dest#^m]]"));
}

/// Preservation contract (PT13): `bob task move` keeps a distinctive
/// authored theme field byte-identical while repairing the moved
/// task's canonical id to the destination note.
#[test]
fn move_preserves_distinctive_theme_field() {
    let source = area(
        "
## Tasks

- [ ] #task Themed move (theme::  WRITE) [id:: inbox__themed] ^themed
- [ ] #task Stay ^stay
",
    );
    let dest = area(
        "
## Tasks
",
    );
    let result = plan(
        &[("inbox.md", &source), ("dest.md", &dest)],
        "inbox",
        "dest",
        vec![block("themed")],
    );
    assert_eq!(result.moves.len(), 1);
    let dest_post = post(&result, "dest.md");
    let moved = dest_post
        .lines()
        .find(|line| line.contains("Themed move"))
        .unwrap_or_else(|| panic!("moved line missing: {dest_post}"));
    assert!(
        moved.contains("(theme::  WRITE)"),
        "theme bytes changed: {moved}"
    );
    assert!(
        moved.contains("[id:: dest__themed]"),
        "id not repaired to dest: {moved}"
    );
    assert!(moved.contains("^themed"), "block id lost: {moved}");
    let source_post = post(&result, "inbox.md");
    assert!(!source_post.contains("Themed move"));
    assert!(source_post.contains("- [ ] #task Stay ^stay"));
}

#[test]
fn move_preserves_canonical_type_field() {
    let source = area(
        "
## Tasks

- [ ] #task Typed move [type:: WRITE] [id:: inbox__themed] ^themed
- [ ] #task Stay ^stay
",
    );
    let dest = area(
        "
## Tasks
",
    );
    let result = plan(
        &[("inbox.md", &source), ("dest.md", &dest)],
        "inbox",
        "dest",
        vec![block("themed")],
    );
    assert_eq!(result.moves.len(), 1);
    let dest_post = post(&result, "dest.md");
    let moved = dest_post
        .lines()
        .find(|line| line.contains("Typed move"))
        .unwrap_or_else(|| panic!("moved line missing: {dest_post}"));
    assert!(
        moved.contains("[type:: WRITE]"),
        "type bytes changed: {moved}"
    );
    let mixed_source = area(
        "
## Tasks

- [ ] #task Mixed move [type:: WRITE] (theme::  WRITE) [id:: inbox__mixed] ^mixed
",
    );
    let mixed_result = plan(
        &[
            ("inbox.md", &mixed_source),
            ("dest.md", &area("\n## Tasks\n")),
        ],
        "inbox",
        "dest",
        vec![block("mixed")],
    );
    let mixed_post = post(&mixed_result, "dest.md");
    let mixed_moved = mixed_post
        .lines()
        .find(|line| line.contains("Mixed move"))
        .expect("mixed moved line missing");
    assert!(mixed_moved.contains("[type:: WRITE]"), "{mixed_moved}");
    assert!(mixed_moved.contains("(theme::  WRITE)"), "{mixed_moved}");
}

/// Preservation contract (R11): `bob task move` keeps a distinctive
/// authored root field byte-identical while repairing the moved
/// task's canonical id to the destination note.
#[test]
fn move_preserves_distinctive_root_field() {
    let source = area(
        "
## Tasks

- [ ] #task Rooted move (root::  sase) [id:: inbox__rooted] ^rooted
- [ ] #task Stay ^stay
",
    );
    let dest = area(
        "
## Tasks
",
    );
    let result = plan(
        &[("inbox.md", &source), ("dest.md", &dest)],
        "inbox",
        "dest",
        vec![block("rooted")],
    );
    assert_eq!(result.moves.len(), 1);
    let dest_post = post(&result, "dest.md");
    let moved = dest_post
        .lines()
        .find(|line| line.contains("Rooted move"))
        .unwrap_or_else(|| panic!("moved line missing: {dest_post}"));
    assert!(
        moved.contains("(root::  sase)"),
        "root bytes changed: {moved}"
    );
    assert!(
        moved.contains("[id:: dest__rooted]"),
        "id not repaired to dest: {moved}"
    );
    assert!(moved.contains("^rooted"), "block id lost: {moved}");
}

#[test]
fn capture_slots_place_moves_in_draft_order_and_report_exact_landings() {
    let source =
        area("\n## Tasks\n- [ ] #task Move X ^x\n- [ ] #task Move Y ^y\n");
    let dest = project(
        "wip",
        "\n## Tasks\n- [ ] #task Existing A ^a\n- [ ] #task Existing B ^b\n",
    );
    let mut request = request("source", "dest", vec![block("x"), block("y")]);
    request.placement = MovePlacement::CaptureSlots(vec![2, 0]);
    request.id_collision = IdCollisionPolicy::Refuse;
    let result = plan_with_defaults(
        &snap(&[("source.md", &source), ("dest.md", &dest)]),
        &request,
    )
    .expect("capture move plan");

    let rows = post(&result, "dest.md")
        .lines()
        .filter(|line| line.contains("#task"))
        .map(str::trim)
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            "- [ ] #task Move Y ^y",
            "- [ ] #task Existing A ^a",
            "- [ ] #task Move X ^x",
            "- [ ] #task Existing B ^b",
        ]
    );
    assert_eq!(result.moves.len(), 2);
    assert_eq!(result.moves[0].old_block_id.as_deref(), Some("y"));
    assert_eq!(result.moves[1].old_block_id.as_deref(), Some("x"));
    assert!(result.moves[0].dest_line < result.moves[1].dest_line);
}

#[test]
fn capture_move_refuses_destination_block_id_collisions() {
    let source = area("\n## Tasks\n- [ ] #task Incoming ^same\n");
    let mut request = request("source", "dest", vec![block("same")]);
    request.id_collision = IdCollisionPolicy::Refuse;
    for existing in ["same", "Same"] {
        let dest = project(
            "wip",
            &format!("\n## Tasks\n- [ ] #task Existing ^{existing}\n"),
        );
        let error = plan_with_defaults(
            &snap(&[("source.md", &source), ("dest.md", &dest)]),
            &request,
        )
        .expect_err("collision should refuse");
        assert!(matches!(
            error,
            PlanError::BlockIdCollision { ref block_id, .. } if block_id == "same"
        ));
    }
}

#[test]
fn movable_roots_share_source_eligibility_and_include_idless_rows() {
    let contents = area(concat!(
        "\n## Tasks\n",
        "- [ ] #task Movable ^movable\n",
        "  - [ ] #task Nested ^nested\n",
        "- [ ] #task Idless\n",
        "- [ ] #task Project task ^prj\n",
        "- [~] #task Unsupported ^unsupported\n",
        "- [x] #task Closed ^closed\n",
    ));
    let roots = movable_roots(Path::new("parent.md"), &contents);
    assert_eq!(roots.len(), 4);
    assert_eq!(roots[0].block_id.as_deref(), Some("movable"));
    assert_eq!(roots[0].disabled_reason, None);
    assert_eq!(roots[1].title, "Idless");
    assert_eq!(roots[1].block_id, None);
    assert_eq!(roots[1].disabled_reason, None);
    assert!(roots[2]
        .disabled_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("project task")));
    assert!(roots[3]
        .disabled_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("checkbox [~]")));
}

#[test]
fn restore_defaults_to_the_bound_source() {
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Done thing [completion:: 2026-11-01] ^a\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    assert_eq!(result.moves.len(), 1);
    assert_eq!(
        result.moves[0].source_path,
        PathBuf::from("done/work_done.md")
    );
    assert_eq!(result.moves[0].dest_path, PathBuf::from("work.md"));
    assert_eq!(result.moves[0].status_symbol, 'x');
    assert!(post(&result, "work.md")
        .contains("Done thing [completion:: 2026-11-01] ^a"));
    assert!(!post(&result, "done/work_done.md").contains("Done thing"));
}

#[test]
fn restore_binds_by_filename_without_metadata() {
    let source = area("## Tasks\n");
    let archive = "- [x] #task Done thing [completion:: 2026-11-01] ^a\n";
    let notes = [("work.md", source.as_str()), ("done/work_done.md", archive)];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    assert_eq!(result.moves.len(), 1);
    assert_eq!(result.moves[0].dest_path, PathBuf::from("work.md"));
}

#[test]
fn restore_orphan_without_dest_refuses() {
    let archive = "- [x] #task Done thing [completion:: 2026-11-01] ^a\n";
    let error = restore_plan_err(
        &[("done/lonely_done.md", archive)],
        "done/lonely_done",
        "",
        vec![block("a")],
    );
    assert!(
        matches!(
            error,
            PlanError::RestoreNoSource { ref path, .. }
                if path == &PathBuf::from("done/lonely_done.md")
        ),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_conflicting_binding_refuses_without_dest() {
    let source = "---\ntype: [[area]]\ndone_tasks: \"[[done/first_done]]\"\n---\n## Tasks\n";
    let first =
        "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n- [x] #task Done thing [completion:: 2026-11-01] ^a\n";
    let second =
        "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n# Other\n";
    let notes = [
        ("work.md", source),
        ("done/first_done.md", first),
        ("done/second_done.md", second),
    ];
    // The reciprocal owner keeps its pair; the extra claimant refuses.
    let error =
        restore_plan_err(&notes, "done/second_done", "", vec![block("a")]);
    assert!(
        matches!(error, PlanError::RestoreNoSource { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_explicit_dest_overrides_binding() {
    let archive = "- [x] #task Done thing [completion:: 2026-11-01] ^a\n";
    let dest = area("## Tasks\n");
    let notes = [
        ("done/lonely_done.md", archive),
        ("other.md", dest.as_str()),
    ];
    let result =
        restore_plan(&notes, "done/lonely_done", "other", vec![block("a")]);
    assert_eq!(result.moves.len(), 1);
    assert_eq!(result.moves[0].dest_path, PathBuf::from("other.md"));
    assert!(post(&result, "other.md")
        .contains("Done thing [completion:: 2026-11-01] ^a"));
}

#[test]
fn restore_refuses_done_destinations() {
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Done thing [completion:: 2026-11-01] ^a\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
        ("done/other_done.md", "archive\n"),
    ];
    let error = restore_plan_err(
        &notes,
        "done/work_done",
        "done/other_done",
        vec![block("a")],
    );
    assert!(
        matches!(
            error,
            PlanError::ArchivePath { role, .. } if role == "destination"
        ),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_refuses_live_sources() {
    let source = area("## Tasks\n\n- [ ] #task Live ^live\n");
    let dest = area("## Tasks\n");
    let notes = [("work.md", source.as_str()), ("other.md", dest.as_str())];
    let error = restore_plan_err(&notes, "work", "other", vec![block("live")]);
    assert!(
        matches!(error, PlanError::RestoreNoSource { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_refuses_recurring_occurrences() {
    let source = paired_source();
    let archive = paired_archive(
        "- [x] #task Weekly [repeat:: weekly] [completion:: 2026-11-01] ^w\n",
    );
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let error =
        restore_plan_err(&notes, "done/work_done", "", vec![block("w")]);
    assert!(
        matches!(error, PlanError::RestoreRecurring { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_refuses_merge_tombstones() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "- [-] #task Retired [cancelled:: 2026-11-01] ^src\n",
        "\t- 🪢 **LINKS:** merged into [[dest#^target]]\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let error =
        restore_plan_err(&notes, "done/work_done", "", vec![block("src")]);
    assert!(
        matches!(error, PlanError::RestoreTombstone { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_refuses_every_configured_merge_label() {
    let source = paired_source();
    let relations = parse_relations_config(
        "relations:\n  merge_labels: [folded into]\n",
        Path::new("/config.yml"),
    )
    .expect("relations config");
    let configured = merge_hold_keys(&relations);
    let default = merge_hold_keys(&RelationsConfig::default());
    for (label, keys, refused) in [
        ("folded into", &configured, true),
        ("Folded  Into", &configured, true),
        ("merged into", &configured, true),
        ("see", &configured, false),
        ("folded into", &default, false),
        ("merged into", &default, true),
    ] {
        let archive = paired_archive(&format!(
            "- [-] #task Retired [cancelled:: 2026-11-01] ^src\n\
             \t- 🪢 **LINKS:** {label} [[dest#^target]]\n",
        ));
        let snapshot = snap(&[
            ("work.md", source.as_str()),
            ("done/work_done.md", archive.as_str()),
        ]);
        let request = MoveRequest {
            restore: true,
            reopen: true,
            allow_closed: true,
            ..request("done/work_done", "", vec![block("src")])
        };
        let plan = plan_task_move_with(
            &snapshot,
            &request,
            &PlanConfig::default(),
            keys,
        );
        let tombstone = matches!(plan, Err(PlanError::RestoreTombstone { .. }));
        assert_eq!(tombstone, refused, "{label} {keys:?}: {plan:?}");
        assert_eq!(plan.is_ok(), !refused, "{label} {keys:?}: {plan:?}");
    }
}

#[test]
fn restore_refuses_prj_lines() {
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Criteria [completion:: 2026-11-01] ^prj\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let error =
        restore_plan_err(&notes, "done/work_done", "", vec![block("prj")]);
    assert!(
        matches!(error, PlanError::ProjectTask { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn restore_reopen_returns_open_without_close_fields() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "- [x] #task Done thing [completion:: 2026-11-01] ^a\n",
        "- [-] #task Dropped [cancelled:: 2026-11-02] ^d\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let mut request =
        restore_request("done/work_done", "", vec![block("a"), block("d")]);
    request.reopen = true;
    let result = plan_with_defaults(&snap(&notes), &request)
        .unwrap_or_else(|error| panic!("restore plan failed: {error}"));
    assert_eq!(result.moves.len(), 2);
    assert!(result.moves.iter().all(|item| item.status_symbol == ' '));
    let dest = post(&result, "work.md");
    assert!(dest.contains("- [ ] #task Done thing ^a"), "{dest}");
    assert!(dest.contains("- [ ] #task Dropped ^d"), "{dest}");
    assert!(!dest.contains("[completion::"), "{dest}");
    assert!(!dest.contains("[cancelled::"), "{dest}");
}

#[test]
fn restore_reopen_strips_the_close_minute_with_its_date() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "- [x] #task Done thing [closed_at:: 2026-11-01T09:15] [completion:: 2026-11-01] ^a\n",
        "- [-] #task Dropped [closed_at:: 2026-11-02T18:00] [cancelled:: 2026-11-02] ^d\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let mut request =
        restore_request("done/work_done", "", vec![block("a"), block("d")]);
    request.reopen = true;
    let result = plan_with_defaults(&snap(&notes), &request)
        .unwrap_or_else(|error| panic!("restore plan failed: {error}"));
    let dest = post(&result, "work.md");
    assert!(dest.contains("- [ ] #task Done thing ^a\n"), "{dest}");
    assert!(dest.contains("- [ ] #task Dropped ^d\n"), "{dest}");
    assert!(!dest.contains("[closed_at::"), "{dest}");
}

#[test]
fn restore_without_reopen_keeps_the_close_minute() {
    let source = paired_source();
    let archive = paired_archive(
        "- [x] #task Done thing [closed_at:: 2026-11-01T09:15] [completion:: 2026-11-01] ^a\n",
    );
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    let dest = post(&result, "work.md");
    assert!(
        dest.contains(
            "- [x] #task Done thing [closed_at:: 2026-11-01T09:15] [completion:: 2026-11-01] ^a"
        ),
        "{dest}"
    );
}

#[test]
fn restore_without_reopen_keeps_close_fields() {
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Done thing [completion:: 2026-11-01] ^a\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    let dest = post(&result, "work.md");
    assert!(
        dest.contains("- [x] #task Done thing [completion:: 2026-11-01] ^a"),
        "{dest}"
    );
}

#[test]
fn restore_trims_only_the_emptied_month_heading() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "## 2026-11\n\n",
        "- [x] #task Old thing [completion:: 2026-10-20] ^old\n\n",
        "## 2026-10\n\n",
        "- [x] #task Older thing [completion:: 2026-09-01] ^older\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("old")]);
    let archive_post = post(&result, "done/work_done.md");
    assert!(!archive_post.contains("## 2026-11"), "{archive_post}");
    assert!(archive_post.contains("## 2026-10"), "{archive_post}");
    assert!(archive_post.contains("Older thing"), "{archive_post}");
    assert!(post(&result, "work.md")
        .contains("Old thing [completion:: 2026-10-20] ^old"));
}

#[test]
fn restore_removes_an_emptied_undated_heading() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "## Undated\n\n",
        "- [x] #task Undated thing ^undated\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result =
        restore_plan(&notes, "done/work_done", "", vec![block("undated")]);
    let archive_post = post(&result, "done/work_done.md");
    assert!(!archive_post.contains("## Undated"), "{archive_post}");
    assert!(archive_post.contains("type: \"[[done]]\""));
    assert!(post(&result, "work.md").contains("Undated thing ^undated"));
}

#[test]
fn restore_keeps_fenced_month_headings() {
    let source = paired_source();
    let archive = paired_archive(concat!(
        "```text\n",
        "## 2026-11\n",
        "```\n\n",
        "- [x] #task Done thing [completion:: 2026-11-01] ^a\n",
    ));
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    let archive_post = post(&result, "done/work_done.md");
    assert!(archive_post.contains("## 2026-11"), "{archive_post}");
}

#[test]
fn restore_repairs_inbound_links_to_the_source() {
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Done thing [completion:: 2026-11-01] ^a\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
        ("notes.md", "See [[done/work_done#^a]].\n"),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    assert!(post(&result, "notes.md").contains("[[work#^a]]"));
}

#[test]
fn album_destinations_refuse_with_owner_guidance() {
    let source = area(
        "
## Tasks

- [ ] #task Move me ^m
",
    );
    let body = area("# Body\n");
    let album = "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Drinks\nrecord:\n  noun: drink\n  fields: {}\n---\n# Drinks\n";
    let error = plan_err(
        &[
            ("src.md", source.as_str()),
            ("body.md", body.as_str()),
            ("drink.md", album),
        ],
        "src",
        "drink",
        vec![block("m")],
    );
    let PlanError::DestKind { detail, .. } = error else {
        panic!("expected a destination refusal");
    };
    assert!(
        detail.contains("is an album and holds no tasks"),
        "{detail}"
    );
    assert!(detail.contains("@drink/ adds a drink"), "{detail}");
    assert!(detail.contains("@body"), "{detail}");
}

fn canonical_day_source(
    intention: &str,
    summary: &str,
    reflection: &str,
) -> String {
    format!(
        "---\nintentions:\n  - {intention:?}\nsummary: {summary:?}\nsummary_digest: {}\nsummary_drafted: 2026-11-19\nreflection: {reflection:?}\ncustom: keep # exact\n---\n# 2026-11-18\n\n- [ ] #task Move me ^mv\n",
        crate::native::intentions::digest(summary)
    )
}

fn canonical_week_bystander(summary: &str) -> String {
    format!(
        "---\nsummary: {summary:?}\nsummary_digest: {}\nsummary_drafted: 2026-11-19\ncustom: preserve this key\n---\n\nWeekly body stays.\n",
        crate::native::intentions::digest(summary)
    )
}

#[test]
fn move_repairs_canonical_owned_fields_and_carries_draft_digests() {
    // A drafted day carries no reflection body: any non-empty reflection
    // would make the note reflected instead of drafted.
    let source = canonical_day_source(
        "Ship [[#^mv|the thing]] today",
        "Did [[#^mv]] and ![[2026/20261118#^mv|emb]]",
        "",
    );
    let dest = area("## Tasks\n\nSee [[2026/20261118#^mv]] here.\n");
    let bystander =
        canonical_week_bystander("Saw [[2026/20261118#^mv]] and [[#^other]].");
    let notes = [
        ("2026/20261118.md", source.as_str()),
        ("work.md", dest.as_str()),
        ("2026/2026-W47.md", bystander.as_str()),
    ];
    let first = plan(&notes, "2026/20261118.md", "work.md", vec![block("mv")]);
    // Dry-run/apply agreement: the pure planner is deterministic.
    let second = plan(&notes, "2026/20261118.md", "work.md", vec![block("mv")]);
    assert_eq!(first.postimages, second.postimages);

    let moved = post(&first, "2026/20261118.md");
    assert!(!moved.contains("- [ ] #task Move me"), "{moved}");
    assert!(
        moved
            .contains("intentions:\n  - \"Ship [[work#^mv|the thing]] today\""),
        "{moved}"
    );
    assert!(
        moved.contains("summary: \"Did [[work#^mv]] and ![[work#^mv|emb]]\""),
        "{moved}"
    );
    assert!(moved.contains("reflection: \"\"\n"), "{moved}");
    assert!(moved.contains("custom: keep # exact\n"), "{moved}");
    let fields = crate::native::intentions::read(
        moved,
        crate::native::intentions::NoteSubject::Day(
            chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(),
        ),
    );
    assert_eq!(
        fields.summary.value.as_deref(),
        Some("Did [[work#^mv]] and ![[work#^mv|emb]]")
    );
    assert_eq!(
        fields.summary_digest.value.as_deref(),
        Some(
            crate::native::intentions::digest(
                "Did [[work#^mv]] and ![[work#^mv|emb]]"
            )
            .as_str()
        )
    );
    assert_eq!(fields.summary_drafted.value.as_deref(), Some("2026-11-19"));
    assert_eq!(
        crate::native::intentions::state::summary_state(&fields),
        crate::native::intentions::state::SummaryState::Drafted
    );

    let weekly = post(&first, "2026/2026-W47.md");
    assert!(
        weekly.contains("summary: \"Saw [[work#^mv]] and [[#^other]].\""),
        "{weekly}"
    );
    assert!(weekly.ends_with("Weekly body stays.\n"), "{weekly}");
    let week_fields = crate::native::intentions::read(
        weekly,
        crate::native::intentions::NoteSubject::Period(
            crate::native::periods::calendar::PeriodId::Week {
                year: 2026,
                week: 47,
            },
        ),
    );
    assert_eq!(
        week_fields.summary_digest.value.as_deref(),
        Some(
            crate::native::intentions::digest(
                "Saw [[work#^mv]] and [[#^other]]."
            )
            .as_str()
        )
    );

    let dest_post = post(&first, "work.md");
    assert!(dest_post.contains("See [[work#^mv]] here."), "{dest_post}");
    // Landing lines are located on the final bytes: the record points at
    // the moved row itself.
    let record = first
        .moves
        .iter()
        .find(|record| record.old_block_id.as_deref() == Some("mv"))
        .expect("move record for ^mv");
    let landing = dest_post
        .lines()
        .position(|line| {
            line.contains("- [ ] #task Move me") && line.contains("^mv")
        })
        .expect("moved row lands in destination")
        + 1;
    assert_eq!(record.dest_line, landing);
    // Owned-only rewrites join the repaired files so previews count them.
    let repaired: std::collections::BTreeMap<_, _> = first
        .repaired_files
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                (file.link_count, file.dependency_token_count),
            )
        })
        .collect();
    assert_eq!(
        repaired.get(&PathBuf::from("2026/20261118.md")),
        Some(&(3, 0)),
        "{repaired:?}"
    );
    assert_eq!(
        repaired.get(&PathBuf::from("2026/2026-W47.md")),
        Some(&(1, 0)),
        "{repaired:?}"
    );
}

#[test]
fn move_repairs_links_but_never_restamps_edited_or_reflected_notes() {
    let drafted = canonical_day_source(
        "Ship [[#^mv]] today",
        "Did [[2026/20261118#^mv]].",
        "",
    );
    // An invalid digest makes the note edited; a reflection body makes it
    // reflected. Both stay unstamped while their links are still repaired.
    let edited = drafted.replace(
        "summary_digest: ",
        "summary_digest: sha256:0000000000000000 # was ",
    );
    let reflected = drafted.replace(
        "reflection: \"\"\n",
        "reflection: \"Kept [[2026/20261118#^mv]].\"\n",
    );
    assert_ne!(edited, drafted);
    assert_ne!(reflected, drafted);
    let dest = area("## Tasks\n");
    let edited_plan = plan(
        &[
            ("2026/20261118.md", edited.as_str()),
            ("work.md", dest.as_str()),
        ],
        "2026/20261118.md",
        "work.md",
        vec![block("mv")],
    );
    let edited_post = post(&edited_plan, "2026/20261118.md");
    assert!(edited_post.contains("Did [[work#^mv]]."), "{edited_post}");
    assert!(
        edited_post.contains("summary_digest: sha256:0000000000000000 # was "),
        "{edited_post}"
    );

    let reflected_notes = [
        ("2026/20261118.md", reflected.as_str()),
        ("work.md", dest.as_str()),
    ];
    let reflected_plan = plan(
        &reflected_notes,
        "2026/20261118.md",
        "work.md",
        vec![block("mv")],
    );
    let reflected_post = post(&reflected_plan, "2026/20261118.md");
    assert!(
        reflected_post.contains("reflection: \"Kept [[work#^mv]].\""),
        "{reflected_post}"
    );
    assert!(
        reflected_post.contains("Did [[work#^mv]]."),
        "{reflected_post}"
    );
    let before_digest = reflected
        .lines()
        .find(|line| line.starts_with("summary_digest:"))
        .expect("reflected fixture carries a digest");
    assert!(reflected_post.contains(before_digest), "{reflected_post}");
}

#[test]
fn move_leaves_ambiguous_owned_targets_untouched() {
    let source = canonical_day_source(
        "Ship it",
        "Links [[src#^mv]] exact, [[SRC#^mv]] ambiguous, and [[#^mv]] pathless.",
        "Done.",
    );
    let twin = "- [ ] #task Twin ^other\n";
    let dest = area("## Tasks\n");
    let notes = [
        ("2026/20261118.md", source.as_str()),
        ("src.md", "- [ ] #task Move me ^mv\n"),
        ("misc/src.md", twin),
        ("work.md", dest.as_str()),
    ];
    let moved = plan(&notes, "src.md", "work.md", vec![block("mv")]);
    // An exact relative target follows the move, but a bare basename that
    // matches two stems never resolves, and a pathless link in a bystander
    // resolves to the bystander itself, so both stay byte-identical.
    let daily = post(&moved, "2026/20261118.md");
    assert!(daily.contains("[[work#^mv]]"), "{daily}");
    assert!(daily.contains("[[SRC#^mv]]"), "{daily}");
    assert!(daily.contains("[[#^mv]]"), "{daily}");
    assert!(!daily.contains("[[src#^mv]]"), "{daily}");
}

#[test]
fn command_settle_leaves_move_with_nothing_note_local() {
    // Fixture proof for phase command-settle: the settled move postimages
    // are a settle fixed point, so a follow-up reconcile plans nothing
    // note-local (q4.3 pins reconcile's note-local pass to `settle_note`).
    let source = area(
        "## Tasks\n\n- [ ] #task Move me ^mv\n- [ ] #task Future work [scheduled:: 2099-01-01] ^future\n",
    );
    let dest = area("## Tasks\n");
    let notes = [("src.md", source.as_str()), ("work.md", dest.as_str())];
    let moved = plan(&notes, "src.md", "work.md", vec![block("mv")]);
    let mut postimages = moved.postimages.clone();
    let fired = crate::native::task_settle::tests::assert_command_settle_holds(
        &mut postimages,
    );
    assert!(fired, "settle must regroup the move notes");
    // The future-scheduled row left in the source settles to Blocked.
    let settled_src = postimages
        .get(Path::new("src.md"))
        .expect("source postimage");
    assert!(
        settled_src.contains("- [?] #task Future work"),
        "{settled_src}"
    );
    // The destination keeps the moved task; a lone Ready row in intake
    // needs no regroup, so the settle fires on the source's Blocked row.
    let settled_dest = postimages
        .get(Path::new("work.md"))
        .expect("dest postimage");
    assert!(
        settled_dest.contains("- [ ] #task Move me ^mv"),
        "{settled_dest}"
    );
}

fn reading_source() -> String {
    area(
        "## Tasks\n\n- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-12-01] ^ref-paper\n",
    )
}

fn reading_dest() -> String {
    area("## Tasks\n")
}

fn reading_ref(parent: &str) -> String {
    format!(
        "---\ntitle: Paper\nparent: \"[[{parent}]]\"\n---\n# Paper\n\n![[bob#^ref-paper]]\n"
    )
}

fn plan_reading_move(notes: &[(&str, &str)]) -> super::MovePlan {
    plan(notes, "bob", "sase_blog", vec![block("ref-paper")])
}

#[test]
fn residence_rule_moves_parent_and_embed_with_the_task() {
    let result = plan_reading_move(&[
        ("bob.md", &reading_source()),
        ("sase_blog.md", &reading_dest()),
        ("ref/papers/paper.md", &reading_ref("bob")),
    ]);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert_eq!(result.ref_parents.len(), 1);
    let update = &result.ref_parents[0];
    assert_eq!(update.note, PathBuf::from("ref/papers/paper.md"));
    assert_eq!(update.from.as_deref(), Some("bob"));
    assert_eq!(update.to, "sase_blog");
    assert_eq!(update.block_id, "ref-paper");
    assert_eq!(update.title, "Paper");
    let rewritten = post(&result, "ref/papers/paper.md");
    assert!(
        rewritten.contains("parent: \"[[sase_blog]]\""),
        "{rewritten}"
    );
    assert!(
        rewritten.contains("![[sase_blog#^ref-paper]]"),
        "{rewritten}"
    );
    let dest = post(&result, "sase_blog.md");
    assert!(
        dest.contains(
            "- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-12-01] ^ref-paper"
        ),
        "{dest}"
    );
}

#[test]
fn residence_rule_ignores_an_ordinary_task_move() {
    let result = plan(
        &[
            (
                "bob.md",
                &area("## Tasks\n\n- [ ] #task Move safely ^move-me\n"),
            ),
            ("sase_blog.md", &reading_dest()),
            ("ref/papers/paper.md", &reading_ref("bob")),
        ],
        "bob",
        "sase_blog",
        vec![block("move-me")],
    );
    assert!(result.ref_parents.is_empty());
    assert!(result.warnings.is_empty());
    assert!(
        !result
            .postimages
            .contains_key(Path::new("ref/papers/paper.md")),
        "untouched ref notes stay out of the write set"
    );
}

#[test]
fn residence_rule_warns_and_skips_on_a_second_claimant() {
    let result = plan_reading_move(&[
        ("bob.md", &reading_source()),
        ("sase_blog.md", &reading_dest()),
        ("ref/papers/paper.md", &reading_ref("bob")),
        (
            "other.md",
            &area(
                "## Tasks\n\n- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-12-01] ^ref-paper\n",
            ),
        ),
    ]);
    assert!(result.ref_parents.is_empty());
    assert_eq!(result.warnings.len(), 1);
    assert!(
        result.warnings[0].contains("2 open reading tasks claim this ref"),
        "{}",
        result.warnings[0]
    );
    // Link repair still heals the embed; only the residence rule refuses
    // the `parent:` write.
    let repaired = post(&result, "ref/papers/paper.md");
    assert!(repaired.contains("parent: \"[[bob]]\""), "{repaired}");
    assert!(repaired.contains("![[sase_blog#^ref-paper]]"), "{repaired}");
}

#[test]
fn residence_rule_warns_and_skips_for_a_nested_destination() {
    let result = plan(
        &[
            ("bob.md", &reading_source()),
            ("projects/nested.md", &project("wip", "## Tasks\n")),
            ("ref/papers/paper.md", &reading_ref("bob")),
        ],
        "bob",
        "projects/nested",
        vec![block("ref-paper")],
    );
    assert!(result.ref_parents.is_empty());
    assert_eq!(result.warnings.len(), 1);
    assert!(
        result.warnings[0].contains("not a vault-root file"),
        "{}",
        result.warnings[0]
    );
    let repaired = post(&result, "ref/papers/paper.md");
    assert!(repaired.contains("parent: \"[[bob]]\""), "{repaired}");
}

#[test]
fn residence_rule_warns_and_skips_when_the_embed_disagrees() {
    let other_ref = "---\ntitle: Paper\nparent: \"[[bob]]\"\n---\n# Paper\n\n![[bob#^ref-other]]\n";
    let result = plan_reading_move(&[
        ("bob.md", &reading_source()),
        ("sase_blog.md", &reading_dest()),
        ("ref/papers/paper.md", other_ref),
    ]);
    assert!(result.ref_parents.is_empty());
    assert_eq!(result.warnings.len(), 1);
    assert!(
        result.warnings[0].contains("managed embed names ^ref-other"),
        "{}",
        result.warnings[0]
    );
    assert!(
        !result
            .postimages
            .contains_key(Path::new("ref/papers/paper.md")),
        "skipped ref notes stay out of the write set"
    );
}

#[test]
fn command_settle_leaves_restore_with_nothing_note_local() {
    // Restore shares the move write pipeline, so the same settle covers it.
    let source = paired_source();
    let archive =
        paired_archive("- [x] #task Done thing [completion:: 2026-11-01] ^a\n");
    let notes = [
        ("work.md", source.as_str()),
        ("done/work_done.md", archive.as_str()),
    ];
    let result = restore_plan(&notes, "done/work_done", "", vec![block("a")]);
    let mut postimages = result.postimages.clone();
    let fired = crate::native::task_settle::tests::assert_command_settle_holds(
        &mut postimages,
    );
    assert!(fired, "settle must regroup the restore destination");
    let settled_dest = postimages
        .get(Path::new("work.md"))
        .expect("dest postimage");
    assert!(settled_dest.contains("Done thing"), "{settled_dest}");
}

/// A question note, a plain note, and a note that also defaults to QUESTION.
fn question_vault(block: &str) -> VaultSnapshot {
    let note = |default: &str, body: &str| {
        format!("---\ntype: [[area]]\n{default}---\n## Tasks\n\n{body}")
    };
    snap(&[
        ("asks.md", &note("task_type: QUESTION\n", block)),
        ("home.md", &note("", "")),
        ("more.md", &note("task_type: question\n", "")),
    ])
}

fn move_question(
    block: &str,
    dest: &str,
    config: &str,
) -> (String, Option<String>) {
    let cfg = parse_plan_config(config, Path::new("/config.yml"))
        .expect("plan config");
    let plan = plan_task_move_with(
        &question_vault(block),
        &request("asks", dest, vec![MoveSelector::Line(6)]),
        &cfg,
        &Default::default(),
    )
    .unwrap_or_else(|error| panic!("plan failed: {error}"));
    let moved = post(&plan, &format!("{dest}.md"))
        .split_once("## Tasks\n")
        .expect("task section")
        .1
        .trim_start_matches('\n')
        .to_string();
    (moved, plan.moves[0].written_type.clone())
}

const QUESTIONS_ON: &str = "questions:\n  type: QUESTION\n  album: question\n";

#[test]
fn moving_a_question_writes_the_type_only_its_note_gave_it() {
    let block = "- [ ] #task Pair it? [created:: 2026-12-01] ^pair\n  - **ANSWER:** Yes\n  - [ ] #task Which one? ^which\n  - [ ] #task Buy it [type:: BUILD] ^buy\n  - [ ] a plain checkbox\n";
    let (moved, written) = move_question(block, "home", QUESTIONS_ON);
    assert_eq!(
        moved,
        "- [ ] #task Pair it? [type:: QUESTION] [created:: 2026-12-01] ^pair\n  - **ANSWER:** Yes\n  - [ ] #task Which one? [type:: QUESTION] ^which\n  - [ ] #task Buy it [type:: BUILD] ^buy\n  - [ ] a plain checkbox\n"
    );
    assert_eq!(written.as_deref(), Some("QUESTION"));
}

#[test]
fn a_move_writes_no_type_when_nothing_would_be_lost() {
    let block = "- [ ] #task Pair it? ^pair\n";
    let own_type = "- [ ] #task Pair it? [type:: QUESTION] ^pair\n";
    let fenced = "- [ ] #task Pair it [type:: BUILD] ^pair\n  ```\n  - [ ] #task Sample ^sample\n  ```\n";
    for (block, dest, config) in [
        // The destination makes it a question too.
        (block, "more", QUESTIONS_ON),
        // So does a vault-wide default.
        (
            block,
            "home",
            "plan:\n  default_type: QUESTION\nquestions:\n  type: QUESTION\n  album: question\n",
        ),
        (own_type, "home", QUESTIONS_ON),
        (fenced, "home", QUESTIONS_ON),
        // Without a `questions:` block nothing changes.
        (block, "home", ""),
    ] {
        assert_eq!(
            move_question(block, dest, config),
            (block.to_string(), None),
            "{dest} with {config:?}"
        );
    }
}

/// A project, its idea note, and notes with links to both.
fn pair_notes(
    status: &str,
    prj: &str,
    main: &str,
    idea: &str,
) -> VaultSnapshot {
    snap(&[
        (
            "sase.md",
            &format!(
                "---\ntype: \"[[project]]\"\nstatus: {status}\n\
                 idea_note: \"[[sase_ideas]]\"\n---\n\n## Tasks\n\n{prj}{main}"
            ),
        ),
        (
            "sase_ideas.md",
            &format!(
                "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\n{idea}"
            ),
        ),
        ("done/sase.md", "- [[sase#^one]] and [[sase_ideas#^two]]\n"),
        ("2026/20261005.md", "- [[sase#^one|One]]\n"),
        ("ref/paper.md", "- [[sase_ideas#^two]] [[sase#^child]]\n"),
    ])
}

fn within_pair(
    source: &str,
    dest: &str,
    selectors: Vec<MoveSelector>,
) -> MoveRequest {
    MoveRequest {
        allow_closed: true,
        placement: MovePlacement::WithinPair,
        id_collision: IdCollisionPolicy::Refuse,
        ..request(source, dest, selectors)
    }
}

#[test]
fn within_a_pair_a_task_moves_whole_and_links_follow() {
    let one = "- [?] #task One ^one\n\t- [ ] #task Child ^child\n\
               \t```sase\n\trun me\n\t```\n\n\tafter a blank line\n";
    for (status, prj) in [
        ("wip", "- [ ] #task #prj Sase ^prj\n"),
        ("wip", "- [?] #task #prj Sase ^prj\n"),
        ("done", "- [x] #task #prj Sase ^prj\n"),
    ] {
        let notes =
            pair_notes(status, prj, one, "## Tasks\n\n- [x] #task Two ^two\n");
        let there = plan_with_defaults(
            &notes,
            &within_pair("sase.md", "sase_ideas.md", vec![block("one")]),
        )
        .unwrap_or_else(|error| panic!("{status}: {error}"));
        assert!(post(&there, "sase_ideas.md").contains(one.trim_end()));
        assert!(!post(&there, "sase.md").contains("#task One"));
        assert_eq!(
            post(&there, "done/sase.md"),
            "- [[sase_ideas#^one]] and [[sase_ideas#^two]]\n"
        );
        assert_eq!(
            post(&there, "2026/20261005.md"),
            "- [[sase_ideas#^one|One]]\n"
        );
        assert_eq!(
            post(&there, "ref/paper.md"),
            "- [[sase_ideas#^two]] [[sase_ideas#^child]]\n"
        );

        let home = plan_with_defaults(
            &notes,
            &within_pair("sase_ideas.md", "sase.md", vec![block("two")]),
        )
        .unwrap_or_else(|error| panic!("{status}: {error}"));
        assert!(post(&home, "sase.md").contains("- [x] #task Two ^two\n"));
        assert!(!post(&home, "sase_ideas.md").contains("^two"));
        assert_eq!(
            post(&home, "done/sase.md"),
            "- [[sase#^one]] and [[sase#^two]]\n"
        );
    }
}

#[test]
fn within_a_pair_a_task_that_waits_for_its_project_moves() {
    let notes = pair_notes(
        "wip",
        "- [ ] #task #prj Sase [id:: sase_prj] ^prj\n",
        "- [?] #task One [dependsOn:: sase_prj] ^one\n",
        "",
    );
    let plan = plan_with_defaults(
        &notes,
        &within_pair("sase.md", "sase_ideas.md", vec![block("one")]),
    )
    .expect("moves");
    // The missing section is added.
    assert!(
        post(&plan, "sase_ideas.md").ends_with(
            "## Tasks\n\n- [?] #task One [dependsOn:: sase_prj] ^one\n"
        ),
        "{}",
        post(&plan, "sase_ideas.md")
    );
}

#[test]
fn only_a_sound_pair_opens_an_idea_note() {
    let notes = pair_notes(
        "wip",
        "- [ ] #task #prj Sase ^prj\n",
        "- [?] #task One ^one\n",
        "## Tasks\n\n- [?] #task Else ^ONE\n",
    );
    let refused = |notes: &VaultSnapshot, request: &MoveRequest| {
        plan_with_defaults(notes, request)
            .expect_err("refused")
            .code()
    };
    // `bob task move` asks with the ordinary placement.
    assert_eq!(
        refused(
            &notes,
            &request("sase.md", "sase_ideas.md", vec![block("one")])
        ),
        "move_dest_kind"
    );
    // An ID that the other note uses is never renamed.
    let inside = within_pair("sase.md", "sase_ideas.md", vec![block("one")]);
    assert_eq!(refused(&notes, &inside), "move_block_id_collision");

    let mut one_way = notes;
    let main = one_way.notes.get_mut(Path::new("sase.md")).unwrap();
    *main = main.replace("idea_note: \"[[sase_ideas]]\"\n", "");
    assert_eq!(refused(&one_way, &inside), "move_not_a_pair");
}
