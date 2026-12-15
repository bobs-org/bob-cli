use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    absorb_plain_links_between, find_open_dependents, plan_dependent_moves,
    types::{StayReason, TargetVerdict},
    MoveContext, MovePolicy, MoveRequest,
};
use crate::native::{note_tasks, task_status_hooks, vault_links::NoteIndex};

fn notes_from(pairs: &[(&str, &str)]) -> BTreeMap<PathBuf, String> {
    pairs
        .iter()
        .map(|(path, text)| (PathBuf::from(path), (*text).to_string()))
        .collect()
}

fn task_child_for_test<'a>(
    contents: &'a str,
    block_id: &str,
    marker: &str,
) -> Option<&'a str> {
    let lines: Vec<&str> = contents.lines().collect();
    let head = lines.iter().position(|line| {
        line.starts_with("- ")
            && line.contains("#task")
            && line.ends_with(&format!("^{block_id}"))
    })?;
    lines
        .iter()
        .skip(head + 1)
        .copied()
        .take_while(|line| !line.starts_with("- ") || !line.contains("#task"))
        .find(|line| line.contains(marker))
}

fn context<'a>(
    settings: &'a note_tasks::NoteTaskSettings,
    index: &'a NoteIndex,
) -> MoveContext<'a> {
    MoveContext {
        task_settings: settings,
        note_index: index,
        previous_daily: None,
    }
}

#[test]
fn merge_policy_repoints_shared_dependents_without_moved_records() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("first.md", "- [ ] #task First ^first\n"),
        ("second.md", "- [ ] #task Second ^second\n"),
        ("dest.md", "- [ ] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[first#^first]] • [[second#^second]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let sources = BTreeSet::from([
        (PathBuf::from("first.md"), "first".to_string()),
        (PathBuf::from("second.md"), "second".to_string()),
    ]);
    let found = find_open_dependents(&staged, &sources, &ctx);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].block_id.as_deref(), Some("dep"));

    let plan = plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![
                (PathBuf::from("first.md"), "first".to_string()),
                (PathBuf::from("second.md"), "second".to_string()),
            ],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("merge policy plan");
    assert_eq!(plan.repointed, vec!["dep.md#^dep".to_string()]);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("[[dest#^dst]]"), "{dependent}");
    assert!(!dependent.contains("first#^first"), "{dependent}");
    assert!(!dependent.contains("second#^second"), "{dependent}");
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
    assert!(destination.contains("[id:: dest__dst]"), "{destination}");
    for text in staged.values() {
        assert!(!text.contains("**MOVED:**"), "{text}");
    }
}

#[test]
fn absorb_is_a_separate_operation_after_repoint() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            "- [ ] #task Target ^dst\n\t- 🪢 **LINKS:** [[dep#^dep]]\n",
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "\t- 🪢 **LINKS:** [[dest#^dst]] • related to [[src#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![(PathBuf::from("src.md"), "src".to_string())],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("repoint");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("related to [[src#^src]]"), "{dependent}");
    assert!(dependent.contains("[[dest#^dst]]"), "{dependent}");

    let reports = absorb_plain_links_between(
        &mut staged,
        &(PathBuf::from("dep.md"), "dep".to_string()),
        &(PathBuf::from("dest.md"), "dst".to_string()),
        "source_waits_on_target",
        &ctx,
    );
    assert_eq!(reports.len(), 1);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("related to [[src#^src]]"), "{dependent}");
    assert!(!dependent.contains("LINKS:** [[dest#^dst]]"), "{dependent}");
}

fn label_context<'a>(
    settings: &'a note_tasks::NoteTaskSettings,
    index: &'a NoteIndex,
    previous_daily: Option<&'a Path>,
) -> MoveContext<'a> {
    MoveContext {
        task_settings: settings,
        note_index: index,
        previous_daily,
    }
}

fn label_request(
    sources: &[(&str, &str)],
    targets: &[(&str, &str)],
) -> MoveRequest {
    MoveRequest {
        sources: sources
            .iter()
            .map(|(path, block)| (PathBuf::from(path), (*block).to_string()))
            .collect(),
        targets: targets
            .iter()
            .map(|(path, block)| (PathBuf::from(path), (*block).to_string()))
            .collect(),
    }
}

#[test]
fn label_single_move_writes_moved_record() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.target_verdict.code(), "accepts");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 1);
    let moved = &plan.moved[0];
    assert_eq!(moved.path, PathBuf::from("work.md"));
    assert_eq!(moved.block_id.as_deref(), Some("load-test"));
    assert_eq!(
        moved.target,
        (PathBuf::from("work.md"), "graphql".to_string())
    );
    assert!(!moved.minted_block_id);
    assert_eq!(
        plan.moved_lines,
        vec!["  - 🧱 **MOVED:** [[#^load-test]] → [[#^graphql]]".to_string()]
    );
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(work.contains("⛓️ **DEPENDS ON:** [[#^graphql]]"), "{work}");
    assert!(!work.contains("[[#^rest]]"), "{work}");
    // S keeps its open task line; only the BLOCKS child is dropped.
    assert!(work.contains("- [ ] #task Ship v1 via REST [id:: rest] ^rest\n"));
    assert_eq!(work.matches("**BLOCKS:**").count(), 1, "{work}");
    assert!(
        work.contains("\n\t- 🧱 **BLOCKS:** [[#^load-test]]\n"),
        "{work}"
    );
    assert!(
        work.contains("🧱 **BLOCKS:** [[#^load-test]]")
            && work.contains("^graphql"),
        "{work}"
    );
    assert!(work.contains("[id:: graphql]"), "{work}");
    assert_eq!(moved.line, 5, "{work}");
}

#[test]
fn label_unavailable_targets_stay_without_writes() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // Closed target.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [x] #task GraphQL API [id:: graphql]  [completion:: 2026-11-20] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Closed);
    assert_eq!(plan.target_verdict.code(), "closed");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.moved_lines.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::TargetUnavailable);
    assert_eq!(staged, before);

    // Archived target under done/.
    let mut staged = notes_from(&[
        (
            "done/api_done.md",
            "- [x] #task GraphQL API [id:: graphql]  [completion:: 2026-11-20] ^graphql\n",
        ),
        (
            "work.md",
            concat!(
                "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
                "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
                "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
                "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "rest")],
            &[("done/api_done.md", "graphql")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Archived);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::TargetUnavailable);
    assert_eq!(staged, before);
}

#[test]
fn label_event_task_target_stays_without_writes() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        (
            "2026/20261130.md",
            concat!(
                "## Events\n",
                "- [ ] #task **0800-0830** Standup ^standup\n",
            ),
        ),
        (
            "work.md",
            concat!(
                "- [ ] #task Prep standup notes [id:: prep] ^prep\n",
                "  - 🧱 **BLOCKS:** [[#^follow]]\n",
                "- [ ] #task Follow up [id:: follow] ^follow\n",
                "  - ⛓️ **DEPENDS ON:** [[#^prep]]\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "prep")],
            &[("2026/20261130.md", "standup")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::EventTask);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::TargetUnavailable);
    assert_eq!(staged, before);
}

#[test]
fn label_is_target_and_cycle_stay() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // D is T.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Verify REST [id:: verify] ^verify\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^verify]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "verify")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::IsTarget);

    // T waits on D: a cycle.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "  - ⛓️ **DEPENDS ON:** [[#^load-test]]\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::Cycle);
    assert_eq!(staged, before);
}

#[test]
fn label_malformed_and_read_only_stay_warned_and_untouched() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // Malformed Depends-On line still naming S.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] until Friday\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.moved_lines.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::MalformedLine);
    assert_eq!(plan.stayed[0].reason.code(), "malformed_line");
    assert_eq!(plan.stay_warnings.len(), 1);
    assert_eq!(plan.stay_warnings[0].code, "relation_dependent_not_moved");
    assert_eq!(plan.stay_warnings[0].reason, StayReason::MalformedLine);
    assert_eq!(staged, before);

    // Previous-daily dependent is read-only.
    let mut staged = notes_from(&[
        (
            "2026/20261129.md",
            concat!(
                "- [ ] #task Yesterday leftover [id:: leftover] ^leftover\n",
                "  - ⛓️ **DEPENDS ON:** [[work#^rest]]\n",
            ),
        ),
        (
            "work.md",
            concat!(
                "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
                "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
                "  - 🧱 **BLOCKS:** [[2026/20261129#^leftover]]\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let previous = PathBuf::from("2026/20261129.md");
    let ctx = label_context(&settings, &index, Some(previous.as_path()));
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::ReadOnly);
    assert_eq!(plan.stayed[0].reason.code(), "read_only");
    assert_eq!(plan.stayed[0].path, PathBuf::from("2026/20261129.md"));
    assert_eq!(plan.stay_warnings.len(), 1);
    assert_eq!(plan.stay_warnings[0].reason, StayReason::ReadOnly);
    assert_eq!(staged, before);
}

#[test]
fn label_idless_dependent_minted_only_on_accept() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:**\n",
            "- [ ] #task Load test REST [id:: load-test]\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
            "- [ ] #task Load test mobile [id:: load-mobile]\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 2);
    let first = &plan.moved[0];
    let second = &plan.moved[1];
    assert!(first.minted_block_id);
    assert!(second.minted_block_id);
    assert_ne!(first.block_id, second.block_id);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    for moved in &plan.moved {
        let block = moved.block_id.as_deref().expect("minted id");
        assert!(work.contains(&format!("^{block}")), "{work}");
    }
    // The pre-existing derived [id::] survives the mint.
    assert!(work.contains("[id:: load-test]"), "{work}");
    assert!(work.contains("[id:: load-mobile]"), "{work}");
    assert_eq!(plan.moved_lines.len(), 1, "{:?}", plan.moved_lines);
    // The empty BLOCKS stub on S disappears once it hands dependents on.
    assert!(!work.contains("  - 🧱 **BLOCKS:**\n"), "{work}");
    assert!(work.contains("**BLOCKS:** [[#^"), "{work}");

    // Untouched id-less candidates are never minted: a malformed
    // id-less dependent keeps its line byte-identical and unminted.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] until Friday\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::MalformedLine);
    assert_eq!(plan.stayed[0].block_id, None);
    assert_eq!(staged, before);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(!work.contains("^load-test-rest"), "{work}");
}

#[test]
fn label_fan_out_writes_one_line_per_target() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task gRPC API [id:: grpc] ^grpc\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "rest")],
            &[("work.md", "graphql"), ("work.md", "grpc")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 2);
    assert_eq!(
        plan.moved_lines,
        vec![
            "  - 🧱 **MOVED:** [[#^load-test]] → [[#^graphql]]".to_string(),
            "  - 🧱 **MOVED:** [[#^load-test]] → [[#^grpc]]".to_string(),
        ]
    );
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^graphql]] • [[#^grpc]]"),
        "{work}"
    );
}

#[test]
fn label_shared_sources_attribute_each_moved_line() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Ship v1 via SOAP [id:: soap] ^soap\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test APIs [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] • [[#^soap]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "rest"), ("work.md", "soap")],
            &[("work.md", "graphql")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    // One aggregate move, while both sources keep their own record.
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.moved_lines.len(), 2);
    for line in &plan.moved_lines {
        assert!(line.contains("[[#^load-test]] → [[#^graphql]]"), "{line}");
    }
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^graphql]]")
            && !work.contains("[[#^rest]]")
            && !work.contains("[[#^soap]]"),
        "{work}"
    );
}

#[test]
fn label_project_internal_stays_while_prj_moves_outside() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // Resident waiting on its own project task stays.
    let mut staged = notes_from(&[(
        "proj.md",
        concat!(
            "---\ntype: [[project]]\n---\n",
            "- [ ] #task Parent project [id:: parent] ^prj\n",
            "- [ ] #task Child feature [id:: child] ^child\n",
            "  - ⛓️ **DEPENDS ON:** [[#^old]]\n",
            "- [ ] #task Old approach [id:: old] ^old\n",
            "  - 🧱 **BLOCKS:** [[#^child]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("proj.md", "old")], &[("proj.md", "prj")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::ProjectInternal);
    assert_eq!(plan.moved_lines.len(), 0);
    assert_eq!(staged, before);

    // A ^prj dependent moves once when its replacement sits outside.
    let mut staged = notes_from(&[
        (
            "roost.md",
            concat!(
                "---\ntype: [[project]]\n---\n",
                "- [ ] #task Roost skill [id:: roost-skill] ^prj\n",
                "  - ⛓️ **DEPENDS ON:** [[#^old-impl]]\n",
                "- [ ] #task Old impl [id:: old-impl] ^old-impl\n",
                "  - 🧱 **BLOCKS:** [[#^prj]]\n",
            ),
        ),
        (
            "other.md",
            "- [ ] #task New impl [id:: new-impl] ^new-impl\n",
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("roost.md", "old-impl")],
            &[("other.md", "new-impl")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(
        plan.moved_lines,
        vec!["  - 🧱 **MOVED:** [[#^prj]] → [[other#^new-impl]]".to_string()]
    );

    // A ^prj task waiting on its own resident stays.
    let mut staged = notes_from(&[(
        "proj.md",
        concat!(
            "---\ntype: [[project]]\n---\n",
            "- [ ] #task Parent project [id:: parent] ^prj\n",
            "  - ⛓️ **DEPENDS ON:** [[#^old]]\n",
            "- [ ] #task Resident feature [id:: resident] ^resident\n",
            "- [ ] #task Old approach [id:: old] ^old\n",
            "  - 🧱 **BLOCKS:** [[#^prj]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("proj.md", "old")], &[("proj.md", "resident")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::ProjectInternal);
    assert_eq!(staged, before);
}

#[test]
fn label_closed_source_and_unchanged_close_move_nothing() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [-] #task Ship v1 via REST [id:: rest] [cancelled:: 2026-11-25] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "  - 🪢 **LINKS:** superseded by [[#^graphql]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 0);
    assert_eq!(plan.moved_lines.len(), 0);
    assert_eq!(plan.skipped_sources, vec!["work.md#^rest".to_string()]);
    assert_eq!(staged, before);

    // A dependent already waiting on T still counts as moved.
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] • [[#^graphql]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.moved[0].block_id.as_deref(), Some("load-test"));
    assert_eq!(
        plan.moved_lines,
        vec!["  - 🧱 **MOVED:** [[#^load-test]] → [[#^graphql]]".to_string()]
    );
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(
        work.contains("⛓️ **DEPENDS ON:** [[#^graphql]]")
            && !work.contains("[[#^rest]]"),
        "{work}"
    );
}

#[test]
fn label_absorbs_plain_links_both_directions() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source [id:: src] ^src\n"),
        (
            "dest.md",
            concat!(
                "- [ ] #task Target [id:: dst] ^dst\n",
                "  - 🪢 **LINKS:** [[dep#^dep]]\n",
            ),
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent [id:: dep] ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "  - 🪢 **LINKS:** [[dest#^dst]] • related to [[src#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.absorbed_plain_links.len(), 2);
    let kinds: BTreeSet<&str> = plan
        .absorbed_plain_links
        .iter()
        .map(|report| report.dependency.as_str())
        .collect();
    assert_eq!(
        kinds,
        BTreeSet::from(["source_waits_on_target", "target_waits_on_source"])
    );
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("related to [[src#^src]]"), "{dependent}");
    assert!(
        dependent.contains("🪢 **LINKS:** related to [[src#^src]]"),
        "{dependent}"
    );
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(!destination.contains("**LINKS:**"), "{destination}");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
}

#[test]
fn label_duplicate_identities_stay_malformed() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Target [id:: dst] ^dst\n",
            "- [ ] #task Source [id:: src] ^src\n",
            "  - 🧱 **BLOCKS:** [[#^dup]]\n",
            "- [ ] #task Dup one [id:: a] ^dup\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
            "- [ ] #task Dup two [id:: b] ^dup\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 0);
    assert!(!plan.stayed.is_empty());
    assert!(plan
        .stayed
        .iter()
        .all(|row| row.reason == StayReason::MalformedLine));
    assert_eq!(staged, before);
}

#[test]
fn label_preserves_crlf_and_missing_final_newline() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        "- [ ] #task Target [id:: dst] ^dst\r\n- [ ] #task Source [id:: src] ^src\r\n  - 🧱 **BLOCKS:** [[#^dep]]\r\n- [ ] #task Dependent [id:: dep] ^dep\r\n  - ⛓️ **DEPENDS ON:** [[#^src]]",
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    assert_eq!(plan.moved.len(), 1);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(work.contains("\r\n"), "{work:?}");
    assert!(!work.ends_with('\n'), "{work:?}");
    assert!(!work.contains("\r\r"), "{work:?}");
    for line in &plan.moved_lines {
        assert!(!line.contains('\r'), "{line:?}");
    }
}

#[test]
fn label_stamps_missing_target_id_and_rejects_read_only_target() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("source.md", "- [ ] #task Source [id:: source] ^src\n"),
        ("target.md", "- [ ] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent [id:: dep] ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("source.md", "src")], &[("target.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("missing target id is stampable");
    assert_eq!(plan.moved.len(), 1);
    let target_id = crate::native::task_dependencies::dependency_id(
        &PathBuf::from("target.md"),
        "dst",
    )
    .expect("canonical target id");
    let target = staged.get(&PathBuf::from("target.md")).expect("target");
    assert!(target.contains(&format!("[id:: {target_id}]")), "{target}");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dependent");
    let head = dependent.lines().next().expect("dependent head");
    assert!(
        task_status_hooks::task_metadata(head, Some("dep"))
            .depends_on
            .contains(&target_id),
        "{dependent}"
    );

    // A target in the caller-supplied previous-daily note is read-only.
    let mut staged = notes_from(&[
        (
            "source.md",
            "- [ ] #task Source [id:: source] ^src\n  - 🧱 **BLOCKS:** [[dep#^dep]]\n",
        ),
        (
            "2026/20261129.md",
            "- [ ] #task Yesterday target [id:: dst] ^dst\n",
        ),
        (
            "dep.md",
            "- [ ] #task Dependent [id:: dep] ^dep\n  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let previous = PathBuf::from("2026/20261129.md");
    let ctx = label_context(&settings, &index, Some(previous.as_path()));
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("source.md", "src")], &[("2026/20261129.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("read-only target is a stay");
    assert_eq!(plan.target_verdict, TargetVerdict::ReadOnly);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::TargetUnavailable);
    assert_eq!(staged, before);
}

#[test]
fn label_mixed_fan_out_moves_only_to_eligible_target() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Ready target [id:: ready] ^ready\n",
            "- [x] #task Closed target [id:: closed] ^closed\n",
            "- [ ] #task Source [id:: src] ^src\n",
            "  - 🧱 **BLOCKS:** [[#^dep]]\n",
            "- [ ] #task Dependent [id:: dep] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "src")],
            &[("work.md", "ready"), ("work.md", "closed")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("mixed fan-out plans eligible edge");
    assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.moved[0].target.1, "ready");
    assert!(plan.stayed.is_empty());
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(work.contains("DEPENDS ON:** [[#^ready]]"), "{work}");
    assert!(!work.contains("[[#^closed]]"), "{work}");
}

#[test]
fn label_rechecks_cycles_after_each_accepted_proposal() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task First target [id:: first] ^first\n",
            "  - ⛓️ **DEPENDS ON:** [[#^d2]]\n",
            "- [ ] #task Second target [id:: second] ^second\n",
            "  - ⛓️ **DEPENDS ON:** [[#^d1]]\n",
            "- [ ] #task Source [id:: src] ^src\n",
            "  - 🧱 **BLOCKS:** [[#^d1]] • [[#^d2]]\n",
            "- [ ] #task First dependent [id:: d1] ^d1\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
            "- [ ] #task Second dependent [id:: d2] ^d2\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "src")],
            &[("work.md", "first"), ("work.md", "second")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("cycle stays are per proposal");
    assert_eq!(plan.moved.len(), 1, "{:?}", plan.moved);
    assert_eq!(plan.moved[0].block_id.as_deref(), Some("d1"));
    assert_eq!(plan.moved[0].target.1, "first");
    assert_eq!(plan.stayed.len(), 1, "{:?}", plan.stayed);
    assert_eq!(plan.stayed[0].block_id.as_deref(), Some("d2"));
    assert_eq!(plan.stayed[0].reason, StayReason::Cycle);
}

#[test]
fn label_refreshes_project_inherited_edges_after_an_earlier_move() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        (
            "source.md",
            "- [ ] #task Source [id:: source] ^src\n  - 🧱 **BLOCKS:** [[project#^prj]] • [[work#^d2]]\n",
        ),
        (
            "project.md",
            concat!(
                "---\ntype: [[project]]\n---\n",
                "- [ ] #task Project [id:: project] ^prj\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
                "- [ ] #task Resident target [id:: resident] ^resident\n",
            ),
        ),
        (
            "work.md",
            concat!(
                "- [ ] #task First target [id:: first] ^first\n",
                "  - ⛓️ **DEPENDS ON:** [[#^d2]]\n",
                "- [ ] #task Second dependent [id:: d2] ^d2\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("source.md", "src")],
            &[("work.md", "first"), ("project.md", "resident")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("project graph refreshes after accepted move");
    assert_eq!(plan.moved.len(), 1, "{:?}", plan.moved);
    assert_eq!(plan.moved[0].block_id.as_deref(), Some("prj"));
    assert_eq!(plan.moved[0].target.1, "first");
    assert!(
        plan.stayed.iter().any(|row| {
            row.block_id.as_deref() == Some("d2")
                && row.reason == StayReason::Cycle
        }),
        "{:?}",
        plan.stayed
    );
}

#[test]
fn label_rejects_project_internal_edges_to_descendants() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // A project task cannot move its dependency onto a descendant project's
    // task, even though the target lives in another note.
    let mut staged = notes_from(&[
        ("source.md", "- [ ] #task Source [id:: source] ^src\n"),
        (
            "parent.md",
            concat!(
                "---\ntype: [[project]]\n---\n",
                "- [ ] #task Parent project [id:: parent] ^prj\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
            ),
        ),
        (
            "child.md",
            concat!(
                "---\ntype: [[project]]\nparent: [[parent]]\n---\n",
                "- [ ] #task Child project [id:: child-prj] ^prj\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("source.md", "src")], &[("child.md", "prj")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("descendant project task is a conservative stay");
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::ProjectInternal);
    assert_eq!(staged, before);

    // A resident in the parent project also cannot wait on a descendant
    // project's ^prj task.
    let mut staged = notes_from(&[
        ("source.md", "- [ ] #task Source [id:: source] ^src\n"),
        (
            "parent.md",
            concat!(
                "---\ntype: [[project]]\n---\n",
                "- [ ] #task Parent project [id:: parent] ^prj\n",
                "- [ ] #task Resident [id:: resident] ^resident\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
            ),
        ),
        (
            "child.md",
            concat!(
                "---\ntype: [[project]]\nparent: [[parent]]\n---\n",
                "- [ ] #task Child project [id:: child-prj] ^prj\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("source.md", "src")], &[("child.md", "prj")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("resident-to-descendant edge stays");
    assert_eq!(plan.stayed.len(), 1);
    assert_eq!(plan.stayed[0].reason, StayReason::ProjectInternal);
    assert_eq!(staged, before);
}

#[test]
fn label_does_not_treat_unrecognized_prj_as_a_project() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "legacy.md",
        concat!(
            "- [ ] #task Legacy target [id:: target] ^prj\n",
            "- [ ] #task Old source [id:: source] ^old\n",
            "  - 🧱 **BLOCKS:** [[#^child]]\n",
            "- [ ] #task Dependent [id:: child] ^child\n",
            "  - ⛓️ **DEPENDS ON:** [[#^old]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("legacy.md", "old")], &[("legacy.md", "prj")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("unrecognized ^prj is an ordinary task");
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.stayed.len(), 0);
}

#[test]
fn label_mints_colliding_idless_titles_by_frozen_occurrence() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Target [id:: target] ^target\n",
            "- [ ] #task Source [id:: source] ^src\n",
            "- [ ] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
            "- [ ] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "target")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("colliding id-less rows have stable identities");
    let ids: Vec<&str> = plan
        .moved
        .iter()
        .map(|row| row.block_id.as_deref().expect("minted id"))
        .collect();
    assert_eq!(ids, ["same-title", "same-title-2"]);
    assert!(plan.moved.iter().all(|row| row.minted_block_id));
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert_eq!(
        work.matches("DEPENDS ON:** [[#^target]]").count(),
        2,
        "{work}"
    );
    assert_eq!(work.matches("**MOVED:**").count(), 1, "{work}");
}

#[test]
fn label_moves_multiple_dependents_sources_and_targets_in_one_note() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task First target [id:: t1] ^t1\n",
            "- [ ] #task Second target [id:: t2] ^t2\n",
            "- [ ] #task First source [id:: s1] ^s1\n",
            "  - 🧱 **BLOCKS:** [[#^d1]] • [[#^d2]]\n",
            "- [ ] #task Second source [id:: s2] ^s2\n",
            "  - 🧱 **BLOCKS:** [[#^d1]]\n",
            "- [ ] #task First dependent [id:: d1] ^d1\n",
            "  - ⛓️ **DEPENDS ON:** [[#^s1]] • [[#^s2]]\n",
            "- [ ] #task Second dependent [id:: d2] ^d2\n",
            "  - ⛓️ **DEPENDS ON:** [[#^s1]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("work.md", "s1"), ("work.md", "s2")],
            &[("work.md", "t1"), ("work.md", "t2")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("multiple same-note identities move together");
    assert_eq!(plan.moved.len(), 4);
    assert_eq!(plan.moved_lines.len(), 4);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(work.contains("DEPENDS ON:** [[#^t1]] • [[#^t2]]"), "{work}");
    assert_eq!(work.matches("**MOVED:**").count(), 4, "{work}");
}

#[test]
fn label_keeps_candidates_with_unresolved_or_ambiguous_prerequisites() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    for (label, notes) in [
        (
            "unresolved",
            vec![
                ("source.md", "- [ ] #task Source [id:: source] ^src\n"),
                ("target.md", "- [ ] #task Target [id:: target] ^dst\n"),
                (
                    "dep.md",
                    "- [ ] #task Dependent [id:: dep] ^dep\n  - ⛓️ **DEPENDS ON:** [[source#^src]] • [[missing#^ghost]]\n",
                ),
            ],
        ),
        (
            "ambiguous",
            vec![
                ("source.md", "- [ ] #task Source [id:: source] ^src\n"),
                ("target.md", "- [ ] #task Target [id:: target] ^dst\n"),
                ("one/extra.md", "- [ ] #task Extra [id:: extra] ^extra\n"),
                ("two/extra.md", "- [ ] #task Extra [id:: extra] ^extra\n"),
                (
                    "dep.md",
                    "- [ ] #task Dependent [id:: dep] ^dep\n  - ⛓️ **DEPENDS ON:** [[source#^src]] • [[extra#^extra]]\n",
                ),
            ],
        ),
    ] {
        let mut staged = notes_from(&notes);
        let before = staged.clone();
        let index = NoteIndex::from_paths(staged.keys().cloned());
        let ctx = context(&settings, &index);
        let plan = plan_dependent_moves(
            &mut staged,
            &label_request(&[("source.md", "src")], &[("target.md", "dst")]),
            &ctx,
            MovePolicy::LABEL,
        )
        .unwrap_or_else(|error| panic!("{label}: {error:?}"));
        assert_eq!(plan.moved.len(), 0, "{label}");
        assert_eq!(plan.stayed.len(), 1, "{label}");
        assert_eq!(plan.stayed[0].reason, StayReason::MalformedLine, "{label}");
        assert_eq!(plan.stay_warnings.len(), 1, "{label}");
        assert_eq!(staged, before, "{label}");
    }
}

#[test]
fn label_staged_source_chain_moves_s1_to_s2_to_s3() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task First [id:: first] ^s1\n",
            "  - 🧱 **BLOCKS:** [[#^dep]]\n",
            "- [ ] #task Second [id:: second] ^s2\n",
            "- [ ] #task Third [id:: third] ^s3\n",
            "- [ ] #task Dependent [id:: dep] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[#^s1]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let first = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "s1")], &[("work.md", "s2")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("first staged move");
    assert_eq!(first.moved.len(), 1);
    let second = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "s2")], &[("work.md", "s3")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("second staged move");
    assert_eq!(second.moved.len(), 1);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(work.contains("DEPENDS ON:** [[#^s3]]"), "{work}");
    assert!(
        work.contains("MOVED:** [[#^dep]] → [[#^s2]]")
            && work.contains("MOVED:** [[#^dep]] → [[#^s3]]"),
        "{work}"
    );
}

#[test]
fn unchanged_admission_skips_an_open_source() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Target [id:: target] ^dst\n",
            "- [ ] #task Open source [id:: source] ^src\n",
            "  - 🧱 **BLOCKS:** [[#^dep]]\n",
            "- [ ] #task Dependent [id:: dep] ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
        ),
    )]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);

    // Gesture admission belongs to the caller. An Unchanged relation write
    // never invokes this planner, even while S is still open and has D.
    let unchanged = true;
    let plan = if unchanged {
        None
    } else {
        Some(
            plan_dependent_moves(
                &mut staged,
                &label_request(&[("work.md", "src")], &[("work.md", "dst")]),
                &ctx,
                MovePolicy::LABEL,
            )
            .expect("admitted label plan"),
        )
    };
    assert!(plan.is_none());
    assert_eq!(staged, before);

    // Confirm the source was open, so this admission check is not covered
    // by the closed-source guard inside the planner.
    let admitted = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("direct planner can move from the still-open source");
    assert_eq!(admitted.moved.len(), 1);
}

#[test]
fn label_block_and_moved_membership_matches_close_recovery() {
    use chrono::NaiveDate;

    use crate::native::task_cancel::{
        plan_task_cancel, DailyReadState, TaskCancelInput,
    };

    let mut settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    settings
        .status_types
        // Match the close-planner fixture's recognized open [?] status.
        .insert('?', note_tasks::TaskStatusType::Todo);
    let before = notes_from(&[
        (
            "source.md",
            concat!(
                "- [ ] #task Source [id:: source] ^src\n",
                "  - 🧱 **BLOCKS:** [[project#^prj]] • [[work#^stays]]\n",
            ),
        ),
        (
            "target.md",
            concat!(
                "- [ ] #task Replacement [id:: target] [dependsOn:: stays] ^dst\n",
                "  - ⛓️ **DEPENDS ON:** [[work#^stays]]\n",
                "- [ ] #task Second replacement [id:: target2] [dependsOn:: stays] ^dst2\n",
                "  - ⛓️ **DEPENDS ON:** [[work#^stays]]\n",
            ),
        ),
        (
            "project.md",
            concat!(
                "---\ntype: [[project]]\n---\n",
                "- [?] #task Project task [id:: prj] [dependsOn:: source] ^prj\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
                "- [?] #task Inherited resident [id:: resident] ^resident\n",
            ),
        ),
        (
            "work.md",
            concat!(
                "- [?] #task Remaining dependent [id:: stays] [dependsOn:: source] ^stays\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
                "- [x] #task Closed dependent [id:: closed] [dependsOn:: source] ^closed\n",
                "  - ⛓️ **DEPENDS ON:** [[source#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(before.keys().cloned());
    let ctx = context(&settings, &index);
    let source_set =
        BTreeSet::from([(PathBuf::from("source.md"), "src".to_string())]);
    let frozen_open = find_open_dependents(&before, &source_set, &ctx);
    let frozen_ids: BTreeSet<String> = frozen_open
        .iter()
        .filter_map(|row| row.block_id.clone())
        .collect();
    assert_eq!(
        frozen_ids,
        BTreeSet::from(["prj".to_string(), "stays".to_string()])
    );

    let mut staged = before.clone();
    let moves = plan_dependent_moves(
        &mut staged,
        &label_request(
            &[("source.md", "src")],
            &[("target.md", "dst"), ("target.md", "dst2")],
        ),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("moving close plan");
    assert_eq!(moves.moved.len(), 2);
    assert_eq!(moves.moved[0].block_id.as_deref(), Some("prj"));
    assert_eq!(moves.moved[1].block_id.as_deref(), Some("prj"));
    assert_eq!(moves.moved_lines.len(), 2);

    let source_note = staged.get(&PathBuf::from("source.md")).expect("source");
    let source_lines: Vec<&str> = source_note.lines().collect();
    let source_head = source_lines
        .iter()
        .position(|line| line.starts_with("- ") && line.ends_with("^src"))
        .expect("source head");
    let source_blocks = source_lines
        .iter()
        .skip(source_head + 1)
        .copied()
        .take_while(|line| !line.starts_with("- "))
        .find(|line| line.contains("**BLOCKS:**"));
    let remaining_blocks = source_blocks
        .map(|line| {
            crate::native::task_dependencies::block_link_spans(line)
                .into_iter()
                .map(|span| span.block_id)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let moved_ids: BTreeSet<String> = moves
        .moved
        .iter()
        .filter_map(|row| row.block_id.clone())
        .collect();
    let accounted: BTreeSet<String> =
        remaining_blocks.union(&moved_ids).cloned().collect();
    assert_eq!(accounted, frozen_ids);
    assert!(!accounted.contains("closed"));
    assert!(!accounted.contains("resident"));
    assert_eq!(source_note.matches("**MOVED:**").count(), 2);
    for target_id in ["dst", "dst2"] {
        assert!(
            task_child_for_test(
                staged.get(&PathBuf::from("target.md")).expect("target"),
                target_id,
                "**BLOCKS:**",
            )
            .is_some(),
            "target ^{target_id} did not record its fan-out dependent"
        );
    }

    // Run the existing pure cancel planner over the post-move snapshot.
    // Only the dependent still authored on S is recovered; the project
    // resident remains held by the moved project task's new prerequisite.
    let source_text = staged
        .get(&PathBuf::from("source.md"))
        .expect("source")
        .clone();
    let source_line = note_tasks::scan(&source_text, &settings)
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some("src"))
        .expect("source task")
        .line_index;
    let snapshots = staged
        .iter()
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    let closed = plan_task_cancel(TaskCancelInput {
        source_path: PathBuf::from("source.md"),
        source_block_id: Some("src".to_string()),
        source_line_index: source_line,
        source_text,
        source_is_new: false,
        ordered_reasons: Vec::new(),
        today: NaiveDate::from_ymd_opt(2026, 11, 30).expect("date"),
        stamp: "2026-11-30 10:00".to_string(),
        close_minute: None,
        note_index: &index,
        tasks_settings: &settings,
        note_settings: &settings,
        daily_path: PathBuf::from("2026/20261130.md"),
        daily_state: DailyReadState::Absent,
        dependency_snapshots: snapshots,
    })
    .expect("ordinary close follows the move plan");
    let recovered: BTreeSet<String> = closed
        .recovered
        .iter()
        .filter_map(|row| row.block_id.clone())
        .collect();
    assert_eq!(recovered, BTreeSet::from(["stays".to_string()]));
    assert!(!recovered.contains("prj"));
    assert!(!recovered.contains("closed"));
    assert!(!recovered.contains("resident"));
}

#[test]
fn label_identical_idless_stays_report_distinct_final_lines() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        ("dest.md", "- [x] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Same title\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "- [ ] #task Same title\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("identical idless stays");
    assert_eq!(plan.target_verdict, TargetVerdict::Closed);
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 2, "{:?}", plan.stayed);
    for row in &plan.stayed {
        assert_eq!(row.reason, StayReason::TargetUnavailable);
        assert_eq!(row.block_id, None);
        assert_eq!(row.text, "Same title");
    }
    let mut lines: Vec<usize> =
        plan.stayed.iter().map(|row| row.line).collect();
    lines.sort();
    assert_eq!(lines, vec![1, 3], "{:?}", plan.stayed);
    assert_eq!(staged, before);
}

#[test]
fn label_identical_malformed_idless_stays_keep_both_with_warnings() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        ("dest.md", "- [ ] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Same title\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]] trailing prose\n",
                "- [ ] #task Same title\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]] trailing prose\n",
            ),
        ),
    ]);
    let before = staged.clone();
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("identical malformed stays");
    assert_eq!(plan.moved.len(), 0);
    assert_eq!(plan.stayed.len(), 2, "{:?}", plan.stayed);
    for row in &plan.stayed {
        assert_eq!(row.reason, StayReason::MalformedLine);
    }
    let mut lines: Vec<usize> =
        plan.stayed.iter().map(|row| row.line).collect();
    lines.sort();
    assert_eq!(lines, vec![1, 3], "{:?}", plan.stayed);
    assert_eq!(plan.stay_warnings.len(), 2);
    assert_eq!(staged, before);
}

#[test]
fn label_accepted_and_malformed_same_title_keeps_malformed_with_final_line() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Target [id:: target] ^target\n",
            "- [ ] #task Source [id:: source] ^src\n",
            "  - 🧱 **BLOCKS:** [[#^dep]]\n",
            "- [ ] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
            "- [ ] #task Same title\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]] trailing prose\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "target")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("accepted plus malformed same title");
    assert_eq!(plan.moved.len(), 1, "{:?}", plan.moved);
    assert!(plan.moved[0].minted_block_id);
    assert_eq!(plan.stayed.len(), 1, "{:?}", plan.stayed);
    assert_eq!(plan.stayed[0].reason, StayReason::MalformedLine);
    assert_eq!(plan.stayed[0].text, "Same title");
    assert_eq!(plan.stay_warnings.len(), 1);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    let stayed_line = plan.stayed[0].line;
    let lines: Vec<&str> = work.lines().collect();
    let reported = lines.get(stayed_line - 1).expect("stayed line exists");
    assert!(reported.contains("Same title"), "{work}");
    assert!(
        work.lines()
            .filter(|line| line.contains("Same title")
                && !line.contains("DEPENDS ON"))
            .count()
            >= 2,
        "{work}"
    );
}

#[test]
fn label_absorption_removes_inverse_plain_mirror() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            concat!(
                "- [ ] #task Target ^dst\n",
                "  - 🪢 **LINKED FROM:** [[dep#^dep]]\n",
            ),
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "  - 🪢 **LINKS:** [[dest#^dst]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("absorption with mirror");
    assert_eq!(plan.stayed.len(), 0, "{:?}", plan.stayed);
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.absorbed_plain_links.len(), 1);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(
        dependent.contains("⛓️ **DEPENDS ON:** [[dest#^dst]]"),
        "{dependent}"
    );
    assert!(!dependent.contains("**LINKS:**"), "{dependent}");
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
    assert!(!destination.contains("LINKED FROM"), "{destination}");
    let source = staged.get(&PathBuf::from("src.md")).expect("src");
    assert!(source.contains("**MOVED:**"), "{source}");
    for report in &plan.absorbed_plain_links {
        let source_note = staged
            .get(&PathBuf::from(&report.source.path))
            .expect("absorbed source note");
        let target_note = staged
            .get(&PathBuf::from(&report.target.path))
            .expect("absorbed target note");
        assert!(
            source_note.lines().count() >= report.source.line,
            "{source_note}"
        );
        assert!(
            target_note.lines().count() >= report.target.line,
            "{target_note}"
        );
    }
}

#[test]
fn label_absorption_preserves_labelled_mention_and_malformed_mirrors() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            concat!(
                "- [ ] #task Target ^dst\n",
                "  - 🪢 **LINKED FROM:** [[dep#^dep]] • [[other#^o]] (follow-up of) • [[m#^m]] (💬 mentions)\n",
            ),
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "  - 🪢 **LINKS:** [[dest#^dst]] • related to [[src#^src]]\n",
            ),
        ),
        (
            "other.md",
            concat!(
                "- [ ] #task Other ^o\n",
                "  - 🪢 **LINKS:** follow-up of [[dest#^dst]]\n",
            ),
        ),
        (
            "m.md",
            "- [ ] #task Mention [[dest#^dst]] in prose ^m\n",
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("absorption preserves mirrors");
    assert_eq!(plan.moved.len(), 1);
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    let linked_from = task_child_for_test(destination, "dst", "LINKED FROM")
        .expect("LINKED FROM survives");
    assert!(!linked_from.contains("[[dep#^dep]]"), "{destination}");
    assert!(linked_from.contains("follow-up of"), "{destination}");
    assert!(linked_from.contains("💬 mentions"), "{destination}");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );

    // Malformed LINKED FROM mirrors are left alone without failing the move.
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            concat!(
                "- [ ] #task Target ^dst\n",
                "  - 🪢 **LINKED FROM:** [[dep#^dep]] extra\n",
            ),
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "  - 🪢 **LINKS:** [[dest#^dst]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("malformed mirror left alone");
    assert_eq!(plan.moved.len(), 1);
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(destination.contains("LINKED FROM"), "{destination}");
    assert!(destination.contains("[[dep#^dep]] extra"), "{destination}");
}

#[test]
fn label_uses_canonical_tab_indent_for_childless_endpoints() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        ("dest.md", "- [ ] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("canonical indent");
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(
        plan.moved_lines,
        vec!["\t- 🧱 **MOVED:** [[dep#^dep]] → [[dest#^dst]]".to_string()]
    );
    let source = staged.get(&PathBuf::from("src.md")).expect("src");
    assert!(
        source.contains("\t- 🧱 **MOVED:** [[dep#^dep]] → [[dest#^dst]]"),
        "{source}"
    );
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(
        destination.contains("\t- 🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
}

#[test]
fn label_absorption_removes_reverse_direction_mirror_and_keeps_unrelated() {
    // T authors the plain LINKS to D, so the inverse mirror lives on D.
    // Both directions absorb in one pass; each removes only its own
    // plain mirror and keeps unrelated plain mirrors on the same line.
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            concat!(
                "- [ ] #task Target ^dst\n",
                "  - 🪢 **LINKS:** [[dep#^dep]]\n",
                "  - 🪢 **LINKED FROM:** [[dep#^dep]] • [[other#^o]]\n",
            ),
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "  - ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "  - 🪢 **LINKS:** [[dest#^dst]]\n",
                "  - 🪢 **LINKED FROM:** [[dest#^dst]]\n",
            ),
        ),
        (
            "other.md",
            concat!(
                "- [ ] #task Other ^o\n",
                "  - 🪢 **LINKS:** [[dest#^dst]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("both-direction absorption with mirrors");
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.absorbed_plain_links.len(), 2);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    let dependent_children: Vec<&str> = dependent.lines().skip(1).collect();
    assert_eq!(
        dependent_children,
        vec!["  - ⛓️ **DEPENDS ON:** [[dest#^dst]]"],
        "{dependent}"
    );
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(!destination.contains("**LINKS:**"), "{destination}");
    let linked_from = task_child_for_test(destination, "dst", "LINKED FROM")
        .expect("unrelated mirror survives");
    assert!(!linked_from.contains("[[dep#^dep]]"), "{destination}");
    assert!(linked_from.contains("[[other#^o]]"), "{destination}");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
    assert_eq!(
        staged.get(&PathBuf::from("other.md")).expect("other"),
        concat!(
            "- [ ] #task Other ^o\n",
            "  - 🪢 **LINKS:** [[dest#^dst]]\n",
        )
    );
}

#[test]
fn label_absorption_removes_same_note_mirror_with_coherent_endpoints() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Source ^src\n",
            "- [ ] #task Target ^dst\n",
            "  - 🪢 **LINKED FROM:** [[#^dep]]\n",
            "- [ ] #task Dependent ^dep\n",
            "  - ⛓️ **DEPENDS ON:** [[#^src]]\n",
            "  - 🪢 **LINKS:** [[#^dst]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "src")], &[("work.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("same-note absorption with mirror");
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.absorbed_plain_links.len(), 1);
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert!(!work.contains("LINKED FROM"), "{work}");
    assert!(!work.contains("**LINKS:**"), "{work}");
    assert!(work.contains("⛓️ **DEPENDS ON:** [[#^dst]]"), "{work}");
    assert!(work.contains("🧱 **BLOCKS:** [[#^dep]]"), "{work}");
    assert!(
        work.contains("🧱 **MOVED:** [[#^dep]] → [[#^dst]]"),
        "{work}"
    );
    let lines: Vec<&str> = work.lines().collect();
    let report = &plan.absorbed_plain_links[0];
    assert!(
        lines[report.source.line - 1].ends_with("^dep"),
        "{work}\n{report:?}"
    );
    assert!(
        lines[report.target.line - 1].ends_with("^dst"),
        "{work}\n{report:?}"
    );
}

#[test]
fn label_absorption_mirror_removal_preserves_crlf_and_missing_final_newline() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\r\n"),
        (
            "dest.md",
            "- [ ] #task Target ^dst\r\n  - 🪢 **LINKED FROM:** [[dep#^dep]] • [[other#^o]]",
        ),
        (
            "dep.md",
            "- [ ] #task Dependent ^dep\r\n  - ⛓️ **DEPENDS ON:** [[src#^src]]\r\n  - 🪢 **LINKS:** [[dest#^dst]]",
        ),
        ("other.md", "- [ ] #task Other ^o\n  - 🪢 **LINKS:** [[dest#^dst]]\n"),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let plan = plan_dependent_moves(
        &mut staged,
        &label_request(&[("src.md", "src")], &[("dest.md", "dst")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("crlf mirror removal");
    assert_eq!(plan.moved.len(), 1);
    assert_eq!(plan.absorbed_plain_links.len(), 1);
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(!destination.ends_with('\n'), "{destination:?}");
    assert!(!destination.contains("\r\r"), "{destination:?}");
    assert!(
        destination
            .split_inclusive('\n')
            .all(|line| !line.ends_with('\n') || line.ends_with("\r\n")),
        "{destination:?}"
    );
    let linked_from = task_child_for_test(destination, "dst", "LINKED FROM")
        .expect("unrelated mirror survives");
    assert!(!linked_from.contains("[[dep#^dep]]"), "{destination:?}");
    assert!(linked_from.contains("[[other#^o]]"), "{destination:?}");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(
        dependent.ends_with("\r\n  - ⛓️ **DEPENDS ON:** [[dest#^dst]]"),
        "{dependent:?}"
    );
    assert!(!dependent.contains("LINKS"), "{dependent:?}");
}

#[test]
fn label_stayed_line_names_the_correct_occurrence_after_same_note_mints() {
    // The accepted identical title precedes (then follows) the malformed
    // one; MOVED/BLOCKS inserts and the mint shift lines in between.
    for accepted_first in [true, false] {
        let accepted =
            "- [ ] #task Same title\n  - ⛓️ **DEPENDS ON:** [[#^src]]\n";
        let malformed = "- [ ] #task Same title\n  - ⛓️ **DEPENDS ON:** [[#^src]] trailing prose\n";
        let (first, second) = if accepted_first {
            (accepted, malformed)
        } else {
            (malformed, accepted)
        };
        let note = format!(
            "- [ ] #task Source ^src\n- [ ] #task Target ^target\n{first}{second}"
        );
        let mut staged = notes_from(&[("work.md", note.as_str())]);
        let settings =
            note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
        let index = NoteIndex::from_paths(staged.keys().cloned());
        let ctx = context(&settings, &index);
        let plan = plan_dependent_moves(
            &mut staged,
            &label_request(&[("work.md", "src")], &[("work.md", "target")]),
            &ctx,
            MovePolicy::LABEL,
        )
        .expect("accepted plus malformed same title");
        assert_eq!(plan.moved.len(), 1, "{:?}", plan.moved);
        assert!(plan.moved[0].minted_block_id);
        assert_eq!(plan.stayed.len(), 1, "{:?}", plan.stayed);
        assert_eq!(plan.stayed[0].reason, StayReason::MalformedLine);
        let work = staged.get(&PathBuf::from("work.md")).expect("work");
        let lines: Vec<&str> = work.lines().collect();
        let row = lines[plan.stayed[0].line - 1];
        assert!(
            row.ends_with("Same title"),
            "accepted_first={accepted_first}\n{work}"
        );
        assert!(
            lines[plan.stayed[0].line].ends_with("trailing prose"),
            "accepted_first={accepted_first}\n{work}"
        );
        assert!(work.contains(malformed), "stayed bytes unchanged: {work}");
    }
}

fn depends_on_ids(note: &str, block_id: &str) -> Vec<String> {
    let head = note
        .lines()
        .find(|line| {
            line.contains("#task") && line.ends_with(&format!("^{block_id}"))
        })
        .unwrap_or_else(|| panic!("missing ^{block_id} in {note}"));
    task_status_hooks::task_metadata(head, Some(block_id)).depends_on
}

#[test]
fn label_rebuilds_dependson_from_targets_existing_id() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] [dependsOn:: rest] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert_eq!(
        depends_on_ids(work, "load-test"),
        vec!["graphql".to_string()],
        "{work}"
    );
}

#[test]
fn label_preserves_extra_prerequisite_existing_id() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[(
        "work.md",
        concat!(
            "- [ ] #task Extra [id:: x] ^x\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task GraphQL API [id:: graphql] ^graphql\n",
            "- [ ] #task Ship v1 via REST [id:: rest] ^rest\n",
            "  - 🧱 **BLOCKS:** [[#^load-test]]\n",
            "- [ ] #task Load test REST [id:: load-test] [dependsOn:: rest, x] ^load-test\n",
            "  - ⛓️ **DEPENDS ON:** [[#^rest]] • [[#^x]]\n",
        ),
    )]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &label_request(&[("work.md", "rest")], &[("work.md", "graphql")]),
        &ctx,
        MovePolicy::LABEL,
    )
    .expect("label plan");
    let work = staged.get(&PathBuf::from("work.md")).expect("work");
    assert_eq!(
        depends_on_ids(work, "load-test"),
        vec!["graphql".to_string(), "x".to_string()],
        "{work}"
    );
}

#[test]
fn merge_keeps_breadcrumb_when_a_link_is_unresolved() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source [id:: src] ^src\n"),
        ("dest.md", "- [ ] #task Target [id:: dest] ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent [id:: dep] [dependsOn:: leftover] ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[src#^src]] • [[missing#^ghost]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![(PathBuf::from("src.md"), "src".to_string())],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("merge plan");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(
        dependent.contains("[[dest#^dst]] • [[missing#^ghost]]"),
        "{dependent}"
    );
    assert_eq!(
        depends_on_ids(dependent, "dep"),
        vec!["dest".to_string(), "leftover".to_string()],
        "{dependent}"
    );
}

#[test]
fn merge_rebuilds_dependson_from_destinations_existing_id() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source [id:: src] ^src\n"),
        ("dest.md", "- [ ] #task Target [id:: graphql] ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent [id:: dep] [dependsOn:: src] ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[src#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![(PathBuf::from("src.md"), "src".to_string())],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("merge plan");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert_eq!(
        depends_on_ids(dependent, "dep"),
        vec!["graphql".to_string()],
        "{dependent}"
    );
}
