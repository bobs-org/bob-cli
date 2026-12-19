//! Tree-close tests: nested embeds, left-open reasons, root policy,
//! and completion-field spacing.
use super::super::tree::{LeftOpenReason, LeftOpenTask};
use super::*;
use crate::native::task_close_fields::{set_close, CloseStatus};

const DATE: &str = "2026-10-05";

fn tree_note() -> String {
    concat!(
        "- [*] #task Fix flaky test ^fix-flaky\n",
        "  - ![[sase#^write-test]]\n",
        "  - ![[sase#^ask-infra]]\n",
        "  - ![[sase#^water]]\n",
        "- [/] #task Write the regression test ^write-test\n",
        "- [?] #task Ask infra ^ask-infra\n",
        "- [/] #task Water plants [repeat:: every week] ^water\n",
    )
    .to_string()
}

#[test]
fn nested_embeds_close_with_blocked_and_recurring_left_open() {
    let mut vault = MemoryVault::new();
    vault.insert("sase.md", &tree_note());
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "fix-flaky",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.warnings.is_empty());
    let root_transition = outcome.root.expect("root closed");
    assert_eq!(root_transition.block_id, "fix-flaky");
    assert_eq!(root_transition.previous_status_symbol, '*');
    assert_eq!(root_transition.status_symbol, 'x');
    assert_eq!(outcome.closed_subtasks.len(), 1);
    assert_eq!(outcome.closed_subtasks[0].block_id, "write-test");
    assert_eq!(outcome.closed_subtasks[0].previous_status_symbol, '/');
    let left: BTreeMap<&str, &LeftOpenTask> = outcome
        .left_open
        .iter()
        .map(|task| (task.block_id.as_str(), task))
        .collect();
    assert_eq!(left.len(), 2);
    assert_eq!(left["ask-infra"].reason, LeftOpenReason::Blocked);
    assert_eq!(left["ask-infra"].status_symbol, '?');
    assert_eq!(left["water"].reason, LeftOpenReason::Recurring);
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(updated.contains(
        "- [x] #task Fix flaky test  [completion:: 2026-10-05] ^fix-flaky"
    ));
    assert!(updated.contains(
        "- [x] #task Write the regression test  [completion:: 2026-10-05] ^write-test"
    ));
    assert!(updated.contains("- [?] #task Ask infra ^ask-infra"));
    assert!(updated
        .contains("- [/] #task Water plants [repeat:: every week] ^water"));
}

#[test]
fn close_link_leaves_a_recurring_descendant_open() {
    // C2: a recurring descendant reached by a tree close stays open with
    // reason `recurring` under both policies.
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [ ] #task Ready root ^root\n",
            "  - ![[sase#^water]]\n",
            "- [/] #task Water plants [repeat:: every week] ^water\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::CloseLink,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some(), "CloseLink closes the Ready root");
    assert!(outcome.closed_subtasks.is_empty());
    let left: BTreeMap<&str, &LeftOpenTask> = outcome
        .left_open
        .iter()
        .map(|task| (task.block_id.as_str(), task))
        .collect();
    assert_eq!(left["water"].reason, LeftOpenReason::Recurring);
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(updated
        .contains("- [/] #task Water plants [repeat:: every week] ^water"));
}

#[test]
fn explicit_completes_blocked_root_while_close_link_refuses_it() {
    let mut vault = MemoryVault::new();
    vault.insert("sase.md", "- [?] #task Blocked root ^blocked\n");
    let root = vault.absolute("sase.md");
    let explicit = complete_task_tree(
        &vault,
        &root,
        "blocked",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("explicit closes a Blocked root");
    assert!(explicit.root.is_some());
    assert!(explicit.left_open.is_empty());
    assert!(explicit.changed_files[&root].contains(
        "- [x] #task Blocked root  [completion:: 2026-10-05] ^blocked"
    ));

    let link = complete_task_tree(
        &vault,
        &root,
        "blocked",
        DATE,
        None,
        RootPolicy::CloseLink,
    )
    .expect("close-link refuses a Blocked root");
    assert!(link.root.is_none());
    assert!(link.changed_files.is_empty());
    assert_eq!(link.left_open.len(), 1);
    assert_eq!(link.left_open[0].block_id, "blocked");
    assert_eq!(link.left_open[0].reason, LeftOpenReason::Blocked);
}

#[test]
fn complete_task_tree_preserves_authored_theme_field_bytes() {
    let mut vault = MemoryVault::new();
    vault.insert("sase.md", "- [ ] #task Ship it (theme::  WRITE) ^ship\n");
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "ship",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    let updated = outcome.changed_files.get(&root).expect("note changed");
    assert!(updated.contains("(theme::  WRITE)"));
    assert_eq!(updated.matches("(theme::  WRITE)").count(), 1);
    assert!(updated.contains(
        "- [x] #task Ship it (theme::  WRITE)  [completion:: 2026-10-05] ^ship"
    ));
}

#[test]
fn complete_task_tree_preserves_canonical_type_field_bytes() {
    let mut vault = MemoryVault::new();
    vault.insert("sase.md", "- [ ] #task Ship it [type:: WRITE] ^ship\n");
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "ship",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    let updated = outcome.changed_files.get(&root).expect("note changed");
    assert!(updated.contains("[type:: WRITE]"));
    assert_eq!(updated.matches("[type:: WRITE]").count(), 1);
}

#[test]
fn complete_task_tree_preserves_authored_root_field_bytes() {
    let mut vault = MemoryVault::new();
    vault.insert("sase.md", "- [ ] #task Ship it (root::  sase) ^ship\n");
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "ship",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    let updated = outcome.changed_files.get(&root).expect("note changed");
    assert!(updated.contains("(root::  sase)"));
    assert_eq!(updated.matches("(root::  sase)").count(), 1);
    assert!(updated.contains(
        "- [x] #task Ship it (root::  sase)  [completion:: 2026-10-05] ^ship"
    ));
}

#[test]
fn completion_field_spacing_with_and_without_block_id() {
    assert_eq!(
        set_close("- [x] #task Done ^done", CloseStatus::Done, DATE, None),
        "- [x] #task Done  [completion:: 2026-10-05] ^done"
    );
    assert_eq!(
        set_close("- [x] #task Done", CloseStatus::Done, DATE, None),
        "- [x] #task Done  [completion:: 2026-10-05]"
    );
    assert_eq!(
        set_close(
            "- [x] #task Done [completion:: 2026-10-01] ^done",
            CloseStatus::Done,
            DATE,
            None,
        ),
        "- [x] #task Done  [completion:: 2026-10-05] ^done"
    );
}

#[test]
fn done_root_is_a_no_op_that_still_closes_open_children() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [x] #task Already done ^done\n",
            "  - ![[sase#^child]]\n",
            "- [ ] #task Open child ^child\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "done",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("done root is a no-op");
    assert!(outcome.root.is_none());
    assert_eq!(outcome.closed_subtasks.len(), 1);
    assert_eq!(outcome.closed_subtasks[0].block_id, "child");
}

#[test]
fn unknown_status_descendant_is_left_open() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [ ] #task Root ^root\n",
            "  - ![[sase#^weird]]\n",
            "- [>] #task Custom open child ^weird\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some());
    assert!(outcome.closed_subtasks.is_empty());
    assert_eq!(outcome.left_open.len(), 1);
    assert_eq!(outcome.left_open[0].block_id, "weird");
    assert_eq!(outcome.left_open[0].reason, LeftOpenReason::UnknownStatus);
}

#[test]
fn embedded_tree_close_leaves_an_anchored_req_unchecked() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "owner.md",
        concat!("- [ ] #task Owner ^owner\n", "  - ![[other#^req-anchor]]\n",),
    );
    vault.insert(
        "other.md",
        concat!(
            "- [ ] #task Other ^other\n",
            "  - [ ] anchored req ^req-anchor\n",
        ),
    );
    let root = vault.absolute("owner.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "owner",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some());
    assert!(outcome.closed_subtasks.is_empty());
    let owner = outcome.changed_files.get(&root).expect("owner closed");
    assert!(
        owner.contains("- [x] #task Owner  [completion:: 2026-10-05] ^owner")
    );
    let other_path = vault.absolute("other.md");
    if let Some(other) = outcome.changed_files.get(&other_path) {
        assert!(other.contains("- [ ] anchored req ^req-anchor"));
        assert!(!other.contains("- [x] anchored req"));
    }
}

#[test]
fn canceled_descendant_is_neither_closed_nor_reported() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [ ] #task Root ^root\n",
            "  - ![[sase#^weird]]\n",
            "- [-] #task Canceled child ^weird\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some());
    assert!(outcome.closed_subtasks.is_empty());
    assert!(outcome.left_open.is_empty());
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(updated.contains("- [-] #task Canceled child ^weird"));
}

#[test]
fn explicit_blocked_descendant_child_stays_open() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [ ] #task Root ^root\n",
            "  - ![[sase#^blocked]]\n",
            "- [?] #task Blocked middle ^blocked\n",
            "  - ![[sase#^child]]\n",
            "- [ ] #task Open child ^child\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some());
    assert!(outcome.closed_subtasks.is_empty());
    assert_eq!(outcome.left_open.len(), 1);
    assert_eq!(outcome.left_open[0].block_id, "blocked");
    assert_eq!(outcome.left_open[0].reason, LeftOpenReason::Blocked);
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(updated.contains("- [?] #task Blocked middle ^blocked"));
    assert!(updated.contains("- [ ] #task Open child ^child"));
}

#[test]
fn explicit_done_descendant_is_not_descended() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [ ] #task Root ^root\n",
            "  - ![[sase#^done]]\n",
            "- [X] #task Done middle ^done\n",
            "  - ![[sase#^child]]\n",
            "- [ ] #task Open child ^child\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert!(outcome.root.is_some());
    assert!(outcome.closed_subtasks.is_empty());
    assert!(outcome.left_open.is_empty());
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(updated.contains("- [X] #task Done middle ^done"));
    assert!(updated.contains("- [ ] #task Open child ^child"));
}

#[test]
fn embedded_links_inside_fenced_sase_blocks_are_ignored_and_bytes_preserved() {
    let mut vault = MemoryVault::new();
    vault.insert(
        "sase.md",
        concat!(
            "- [/] #task Root ^root\n",
            "  - ![[sase#^real]]\n",
            "  ```sase\n",
            "echo ![[sase#^ignored]]\n",
            "  - ![[sase#^ignored]]\n",
            "  ```\n",
            "- [/] #task Real subtask ^real\n",
            "- [ ] #task Ignored recipe link ^ignored\n",
        ),
    );
    let root = vault.absolute("sase.md");
    let outcome = complete_task_tree(
        &vault,
        &root,
        "root",
        DATE,
        None,
        RootPolicy::Explicit,
    )
    .expect("tree closes");
    assert_eq!(outcome.closed_subtasks.len(), 1);
    assert_eq!(outcome.closed_subtasks[0].block_id, "real");
    let updated = outcome.changed_files.get(&root).expect("sase.md changed");
    assert!(
        updated.contains("- [ ] #task Ignored recipe link ^ignored"),
        "{updated}"
    );
    assert!(
        updated.contains(
            "  ```sase\necho ![[sase#^ignored]]\n  - ![[sase#^ignored]]\n  ```"
        ),
        "{updated}"
    );
}
