use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    absorb_plain_links_between, find_open_dependents, plan_dependent_moves,
    types::{StayReason, TargetVerdict},
    MoveContext, MovePolicy, MoveRequest,
};
use crate::native::{note_tasks, vault_links::NoteIndex};

fn notes_from(pairs: &[(&str, &str)]) -> BTreeMap<PathBuf, String> {
    pairs
        .iter()
        .map(|(path, text)| (PathBuf::from(path), (*text).to_string()))
        .collect()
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
        work.contains("\n  - 🧱 **BLOCKS:** [[#^load-test]]\n"),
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
