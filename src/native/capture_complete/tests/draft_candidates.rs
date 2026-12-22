use super::{
    super::{
        cli::build_cli,
        model::{Candidates, DraftAwareCandidate},
        shell::shell_completion,
    },
    result, result_with_draft_candidates, result_with_draft_scope, write_file,
    write_settings, TempDir,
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
fn closed_scope_leaves_draft_rows_out_unless_the_query_names_the_draft() {
    let temp = draft_vault();
    write_file(
        &temp.path().join("history.md"),
        "- [x] #task Closed target [completion:: 2026-12-20] ^closed-target\n",
    );
    for sigil in ["&", "~", "~~"] {
        let raw = format!("First task\n\nOwner {sigil}");
        let open =
            result_with_draft_scope(temp.path(), &raw, raw.len(), true, false);
        assert_eq!(draft_rows(&open).len(), 1, "{sigil}");

        // A draft task is always open, so `-C` lists closed rows alone and
        // `-D` changes nothing.
        let closed =
            result_with_draft_scope(temp.path(), &raw, raw.len(), true, true);
        assert!(draft_rows(&closed).is_empty(), "{sigil}");
        let plain =
            result_with_draft_scope(temp.path(), &raw, raw.len(), false, true);
        let json = serde_json::to_value(&closed).expect("closed JSON");
        assert_eq!(
            json,
            serde_json::to_value(&plain).expect("plain closed JSON"),
            "{sigil}"
        );
        let ids: Vec<_> = json["candidates"]
            .as_array()
            .expect("candidate array")
            .iter()
            .map(|row| row["block_id"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(ids, ["closed-target"], "{sigil}");

        // `^` names the draft, so its rows stay in either scope.
        let raw = format!("{raw}^");
        let named =
            result_with_draft_scope(temp.path(), &raw, raw.len(), true, true);
        assert_eq!(draft_rows(&named).len(), 1, "{sigil}^");
    }

    // `*` is open-only: `-C` does nothing there, so its draft rows stay.
    let raw = "First task\n\nOwner *";
    let blocked =
        result_with_draft_scope(temp.path(), raw, raw.len(), true, true);
    assert_eq!(draft_rows(&blocked).len(), 1);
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

/// Every row the picker offers for a caret at the end of `needle`.
fn picked(
    raw: &str,
    needle: &str,
) -> Vec<super::super::model::DraftTaskCandidate> {
    let temp = draft_vault();
    let cursor = raw.find(needle).expect("needle") + needle.len();
    let result = result_with_draft_candidates(temp.path(), raw, cursor, true);
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("{raw:?}: draft-aware candidates expected")
    };
    rows.into_iter()
        .filter_map(|row| match row {
            DraftAwareCandidate::Draft(row) => Some(row),
            _ => None,
        })
        .collect()
}

#[test]
fn project_rows_pick_other_items_by_name_never_as_previous() {
    use super::super::model::DraftTaskRelation;
    // `&-` on a row is the bullet above it, so the item above the project
    // needs its ID even though it is the item before.
    let raw = "First task\n\nPlan @home^trip@\n- Book\n- Pack &";
    let rows = picked(raw, "Pack &");
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.in_draft.item, 1);
    assert_eq!(row.in_draft.relation, DraftTaskRelation::Above);
    assert!(row.replacement.starts_with("&^"), "{row:?}");
    assert!(row.disabled_reason.is_none(), "{row:?}");
    let mut edited = raw.to_string();
    for edit in row.draft_edits.iter().rev() {
        edited.replace_range(edit.start..edit.end, &edit.replacement);
    }
    let parsed = crate::native::capture_language::parse_for_editor(&edited);
    let entry = &parsed.items[1].dependencies[0];
    assert_eq!(entry.owner.sub_bullet(), Some(1), "{edited:?}");
    let found = entry.draft_resolution.as_ref().expect("resolved");
    assert_eq!((found.item, found.sub_bullet), (0, None), "{edited:?}");

    // The header still owns no picker for its rows' neighbours, and an item
    // after the project still reaches `^prj` with `-`.
    let rows = picked("Plan @home^trip@\n- Book\n\nCall &", "Call &");
    assert_eq!(rows[0].replacement, "&-");
    assert_eq!(rows[0].in_draft.relation, DraftTaskRelation::Previous);
}

#[test]
fn each_project_row_tracks_its_own_picks() {
    // A sibling's link leaves the task pickable; the row's own does not.
    let raw = "First @home^first\n\nPlan @home^trip@\n- Book &^first\n- Pack &";
    let rows = picked(raw, "Pack &");
    assert!(rows[0].disabled_reason.is_none(), "{rows:?}");
    let raw = "First @home^first\n\nPlan @home^trip@\n- Book\n- Pack &^first &";
    let rows = picked(raw, "&^first &");
    assert_eq!(
        rows[0].disabled_reason.as_deref(),
        Some("already added as a prerequisite")
    );
    // Naming a row is not naming its project.
    let raw = "Plan @home^trip@\n- Book ^book\n\nCall &^book &";
    let rows = picked(raw, "&^book &");
    assert_eq!(rows[0].replacement, "&-");
    assert!(rows[0].disabled_reason.is_none(), "{rows:?}");
}

#[test]
fn picks_that_would_close_a_loop_through_a_row_are_disabled() {
    let raw = "First @home^first &^book\n\nPlan @home^trip@\n- Book ^book &";
    let rows = picked(raw, "^book &");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].in_draft.item, 1);
    assert_eq!(rows[0].replacement, "");
    assert_eq!(
        rows[0].disabled_reason.as_deref(),
        Some("would create a dependency cycle")
    );
}

#[test]
fn suggested_ids_avoid_the_drafts_project_rows() {
    let raw = "Book\n\nMiddle\n\nPlan @home^trip@\n- Reserve ^book\n- ^book-2\n\nOwner &";
    let rows = picked(raw, "Owner &");
    let book = rows
        .iter()
        .find(|row| row.in_draft.item == 1)
        .expect("first item");
    let taken = ["&^book", "&^book-2"];
    assert!(book.replacement.starts_with("&^"), "{book:?}");
    assert!(!taken.contains(&book.replacement.as_str()), "{book:?}");
    assert!(book.disabled_reason.is_none(), "{book:?}");
}
