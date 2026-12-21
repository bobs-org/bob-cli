use super::{
    super::{
        cli::build_cli,
        model::{Candidates, DraftAwareCandidate},
        shell::shell_completion,
    },
    result, result_with_draft_candidates, write_file, write_settings, TempDir,
};
use crate::native::capture_language::CompletionContext;

fn draft_vault() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-complete-draft");
    write_settings(temp.path());
    write_file(
        &temp.path().join("tasks.md"),
        "- [ ] #task Vault-only target ^vault-target\n",
    );
    temp
}

fn draft_rows(
    result: &super::super::model::CaptureCompleteResult,
) -> Vec<serde_json::Value> {
    serde_json::to_value(result)
        .expect("completion JSON")
        .get("candidates")
        .and_then(serde_json::Value::as_array)
        .expect("candidate array")
        .iter()
        .filter(|row| {
            row.get("group").and_then(serde_json::Value::as_str)
                == Some("in_draft")
        })
        .cloned()
        .collect()
}

#[test]
fn flag_adds_in_capture_rows_before_vault_rows_and_omission_stays_legacy() {
    let temp = draft_vault();
    let raw = "First task\n\nOwner &";
    let legacy = result(temp.path(), raw, raw.len());
    assert_eq!(legacy.context, Some(CompletionContext::TaskDependency));
    assert!(draft_rows(&legacy).is_empty());

    let result =
        result_with_draft_candidates(temp.path(), raw, raw.len(), true);
    assert_eq!(result.context, Some(CompletionContext::TaskDependency));
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("draft-aware dependency candidates expected")
    };
    assert!(matches!(rows.first(), Some(DraftAwareCandidate::Draft(_))));
    assert!(matches!(
        rows.last(),
        Some(DraftAwareCandidate::Dependency(_))
    ));
    let DraftAwareCandidate::Draft(previous) = &rows[0] else {
        unreachable!()
    };
    assert_eq!(previous.replacement, "&-");
    assert_eq!(previous.group, "in_draft");
    assert_eq!(previous.task_ref, "draft:1");
    assert_eq!(previous.in_draft.item, 1);
    assert_eq!(
        previous.in_draft.relation,
        super::super::model::DraftTaskRelation::Previous
    );
}

#[test]
fn caret_query_returns_draft_only_single_edit_rows_without_the_flag() {
    let temp = draft_vault();
    let raw = "First task\n\nOwner &^";
    let result = result(temp.path(), raw, raw.len());
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("caret query should use draft rows only")
    };
    assert_eq!(rows.len(), 1);
    let DraftAwareCandidate::Draft(row) = &rows[0] else {
        panic!("vault rows must not appear for an explicit draft query")
    };
    assert_eq!(row.replacement, "&-");
    assert!(row.draft_edits.is_empty());
}

#[test]
fn unnamed_non_adjacent_pick_has_two_reparse_verified_edits() {
    let temp = draft_vault();
    let raw = "First task\n\nMiddle task\n\nOwner &";
    let result =
        result_with_draft_candidates(temp.path(), raw, raw.len(), true);
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("draft-aware dependency candidates expected")
    };
    let DraftAwareCandidate::Draft(first) = rows
        .iter()
        .find(|row| matches!(row, DraftAwareCandidate::Draft(d) if d.in_draft.item == 1))
        .expect("first task row")
    else {
        unreachable!()
    };
    assert!(first.disabled_reason.is_none(), "{first:?}");
    assert_eq!(first.draft_edits.len(), 2);
    assert!(first.replacement.starts_with("&^"));
    assert!(first
        .action_summary
        .as_deref()
        .unwrap()
        .contains("names item 1"));
    let edited = {
        let mut text = raw.to_string();
        for edit in first.draft_edits.iter().rev() {
            text.replace_range(edit.start..edit.end, &edit.replacement);
        }
        text
    };
    let parsed = crate::native::capture_language::parse_for_editor(&edited);
    let owner = parsed.items.last().expect("owner item");
    assert_eq!(
        owner.dependencies[0]
            .draft_resolution
            .as_ref()
            .unwrap()
            .item,
        0
    );
    assert!(first
        .final_cursor
        .is_some_and(|cursor| cursor <= edited.len()));
}

#[test]
fn existing_edges_and_dependency_cycles_disable_draft_rows() {
    let temp = draft_vault();
    let duplicate = "@tasks^first First task\n\n@tasks^owner Owner &^first &";
    let duplicate_result = result_with_draft_candidates(
        temp.path(),
        duplicate,
        duplicate.len(),
        true,
    );
    let duplicate_row = draft_rows(&duplicate_result)
        .into_iter()
        .find(|row| row["in_draft"]["item"] == 1)
        .expect("existing dependency row");
    assert_eq!(duplicate_row["replacement"], "");
    assert_eq!(
        duplicate_row["disabled_reason"],
        "already added as a prerequisite"
    );

    let cycle = "@tasks^alpha Alpha &^beta\n\n@tasks^beta Beta &";
    let cycle_result =
        result_with_draft_candidates(temp.path(), cycle, cycle.len(), true);
    let cycle_row = draft_rows(&cycle_result)
        .into_iter()
        .find(|row| row["in_draft"]["item"] == 1)
        .expect("cycle candidate");
    assert_eq!(cycle_row["replacement"], "");
    assert!(cycle_row["disabled_reason"]
        .as_str()
        .is_some_and(|reason| reason.contains("cycle")));
}

#[test]
fn relation_sigils_share_draft_rows_and_shell_uses_single_edits() {
    let temp = draft_vault();
    for (sigil, context) in [
        ("*", CompletionContext::BlockedTask),
        ("~", CompletionContext::RelationTo),
        ("~~", CompletionContext::RelationFrom),
    ] {
        let raw = format!("First task\n\nOwner {sigil}");
        let result =
            result_with_draft_candidates(temp.path(), &raw, raw.len(), true);
        assert_eq!(result.context, Some(context));
        assert!(!draft_rows(&result).is_empty(), "{sigil}");
    }

    let raw = "First task\n\nMiddle task\n\nOwner &";
    let shell = shell_completion(temp.path(), raw, raw.len())
        .expect("shell completion")
        .expect("draft relation shell rows");
    assert!(shell.rows.iter().any(|row| {
        row.full.ends_with("&-") && row.group == "In this capture"
    }));
    assert!(!shell.rows.iter().any(|row| row.group == "In this capture"
        && row.full.contains("^first-task")));
}

#[test]
fn cli_exposes_the_draft_candidates_flag_and_rejects_links_only() {
    let help = build_cli()
        .try_get_matches_from(["capture-complete", "--help"])
        .expect_err("--help exits")
        .to_string();
    assert!(help.contains("-D, --draft-candidates"), "{help}");

    let error = build_cli()
        .try_get_matches_from([
            "capture-complete",
            "-c",
            "1",
            "-L",
            "-D",
            "--",
            "x",
        ])
        .expect_err("draft and prose completion modes conflict");
    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}
