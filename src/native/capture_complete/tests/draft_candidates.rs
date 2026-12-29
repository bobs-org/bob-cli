use super::{
    super::{
        cli::build_cli,
        model::{
            Candidates, DraftAwareCandidate, DraftTaskCandidate,
            DraftTaskRelation,
        },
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
    assert_eq!(previous.in_draft.relation, DraftTaskRelation::Previous);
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

/// A vault with a project under an area, for the guards on project edges.
fn project_vault() -> TempDir {
    let temp = draft_vault();
    write_file(
        &temp.path().join("home.md"),
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n- [ ] #task Buy milk ^milk\n  - Oat ^oat\n",
    );
    write_file(
        &temp.path().join("work.md"),
        "---\ntype: \"[[project]]\"\nstatus: wip\nparent: \"[[home]]\"\n---\n\n## Tasks\n\n- [ ] #task Work project ^prj\n",
    );
    temp
}

/// The picker for a caret at the end of `needle`.
fn pick_at(
    vault: &TempDir,
    raw: &str,
    needle: &str,
) -> super::super::model::CaptureCompleteResult {
    let cursor = raw.find(needle).expect("needle") + needle.len();
    result_with_draft_candidates(vault.path(), raw, cursor, true)
}

fn draft_only(
    result: super::super::model::CaptureCompleteResult,
) -> Vec<DraftTaskCandidate> {
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("draft-aware candidates expected")
    };
    rows.into_iter()
        .filter_map(|row| match row {
            DraftAwareCandidate::Draft(row) => Some(row),
            _ => None,
        })
        .collect()
}

/// Every draft row the picker offers for a caret at the end of `needle`.
fn picked(raw: &str, needle: &str) -> Vec<DraftTaskCandidate> {
    draft_only(pick_at(&project_vault(), raw, needle))
}

/// `(task_ref, relation, whether it can be picked)` of each row.
fn listed(rows: &[DraftTaskCandidate]) -> Vec<(&str, DraftTaskRelation, bool)> {
    rows.iter()
        .map(|row| {
            assert_eq!(
                row.disabled_reason.is_some(),
                row.replacement.is_empty()
            );
            (
                row.task_ref.as_str(),
                row.in_draft.relation,
                row.disabled_reason.is_none(),
            )
        })
        .collect()
}

/// Apply a row as a client does: its edits, or its replacement at the token.
fn applied(raw: &str, token: &str, row: &DraftTaskCandidate) -> String {
    assert!(row.disabled_reason.is_none(), "{row:?}");
    let mut edited = raw.to_string();
    if row.draft_edits.is_empty() {
        let start = raw.find(token).expect("token");
        edited.replace_range(start..start + token.len(), &row.replacement);
        return edited;
    }
    assert_eq!(row.draft_edits.len(), 2);
    let mut edits: Vec<_> = row.draft_edits.iter().collect();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    for edit in edits {
        edited.replace_range(edit.start..edit.end, &edit.replacement);
    }
    let cursor = row.final_cursor.expect("splice cursor");
    assert!(edited[..cursor].ends_with(&row.replacement), "{edited:?}");
    edited
}

/// Where the last typed modifier with `raw` text resolves.
fn resolved(draft: &str, raw: &str) -> (usize, Option<usize>) {
    let parsed = crate::native::capture_language::parse_for_editor(draft);
    let dependencies = parsed
        .items
        .iter()
        .flat_map(|item| item.dependencies.iter().chain(&item.blocked_tasks))
        .map(|entry| (&entry.raw, &entry.draft_resolution));
    let relations = parsed
        .items
        .iter()
        .flat_map(|item| &item.relations)
        .map(|entry| (&entry.raw, &entry.draft_resolution));
    let found = dependencies
        .chain(relations)
        .filter(|(typed, _)| *typed == raw)
        .last()
        .unwrap_or_else(|| panic!("{raw} in {draft:?}"));
    let found = found
        .1
        .as_ref()
        .unwrap_or_else(|| panic!("{raw} resolves in {draft:?}"));
    (found.item, found.sub_bullet)
}

#[test]
fn a_project_bullet_picks_its_neighbours_first_with_every_sigil() {
    use DraftTaskRelation::{Above, Below, Previous};
    for (sigil, context) in [
        ("&", CompletionContext::TaskDependency),
        ("*", CompletionContext::BlockedTask),
        ("~", CompletionContext::RelationTo),
        ("~~", CompletionContext::RelationFrom),
    ] {
        let raw = format!(
            "First\n\nPlan @home^trip@\n- Book\n  - by phone\n- Pay\n- Pack {sigil}\n- Go ^go\n\nCall"
        );
        let result = pick_at(&project_vault(), &raw, &format!("Pack {sigil}"));
        assert_eq!(result.context, Some(context));
        let owner = result.owner.as_ref().expect("owner");
        assert_eq!(owner.text.as_deref(), Some("Pack"), "{sigil}");
        assert_eq!(owner.target.route.as_deref(), Some("home_trip"), "{sigil}");
        let rows = draft_only(result);
        // Keys count every authored bullet, nested ones too.
        assert_eq!(
            listed(&rows),
            [
                ("draft:2.3", Previous, true),
                ("draft:2.1", Above, true),
                ("draft:1", Above, true),
                ("draft:2.5", Below, true),
                ("draft:3", Below, true),
            ],
            "{sigil}"
        );
        let tokens: Vec<_> =
            rows.iter().map(|row| row.replacement.as_str()).collect();
        assert_eq!(tokens[0], format!("{sigil}-"));
        assert_eq!(tokens[3], format!("{sigil}^go"));
        assert_eq!(rows[1].in_draft.item, 2);
        assert_eq!(rows[1].route.as_deref(), Some("home_trip"));
        assert_eq!(
            rows[1].action_summary.as_deref(),
            Some(
                format!("Inserts {sigil}^book and names “Book” ^book").as_str()
            )
        );
        for (row, at) in rows.iter().zip([
            (1, Some(2)),
            (1, Some(0)),
            (0, None),
            (1, Some(4)),
            (2, None),
        ]) {
            let token = format!(" {sigil}\n- Go");
            let start = raw.find(&token).expect("token") + 1;
            let edited = if row.draft_edits.is_empty() {
                let mut edited = raw.clone();
                edited.replace_range(
                    start..start + sigil.len(),
                    &row.replacement,
                );
                edited
            } else {
                applied(&raw, sigil, row)
            };
            assert_eq!(resolved(&edited, &row.replacement), at, "{edited:?}");
        }
    }
}

#[test]
fn dash_is_offered_only_for_the_task_it_would_name() {
    use DraftTaskRelation::{Above, Previous};
    for (raw, expected) in [
        // The first bullet has no previous task, even below another item.
        (
            "First\n\nPlan @home^trip@\n- Pack &",
            vec![("draft:1", Above, true)],
        ),
        // `-` does not skip a section, a move, or a choice.
        (
            "Plan @home^trip@\n- Book\n- **Ideas**\n  - x\n- Pack &",
            vec![("draft:1.1", Above, true)],
        ),
        (
            "Plan @home^trip@\n- Book\n- ^milk\n- Pack &",
            vec![("draft:1.1", Above, true)],
        ),
        (
            "Plan @home^trip@\n- Book\n- ^^\n- Pack &",
            vec![("draft:1.1", Above, true)],
        ),
        // After a whole project it is the project, not the last bullet.
        (
            "Plan @home^trip@\n- Book\n\nPack &",
            vec![("draft:1", Previous, true), ("draft:1.1", Above, true)],
        ),
    ] {
        let rows = picked(raw, "Pack &");
        assert_eq!(listed(&rows), expected, "{raw:?}");
    }
}

#[test]
fn splices_name_a_task_on_either_side_of_the_reference() {
    // (draft, needle, row key, text after the pick, resolved target)
    for (raw, needle, key, expected, at) in [
        // An ID goes right after the title, ahead of other markers.
        (
            "Plan @home^trip@\r\n- Füße heben &home:milk\r\n- Pay\r\n- Pack &",
            "Pack &",
            "draft:1.1",
            "Plan @home^trip@\r\n- Füße heben ^f-e-heben &home:milk\r\n- Pay\r\n- Pack &^f-e-heben",
            (0, Some(0)),
        ),
        (
            "Plan @home^trip@\r\n- Pack *\r\n- Bücher\r\n- Same\r\n- Same",
            "Pack *",
            "draft:1.4",
            "Plan @home^trip@\r\n- Pack *^same\r\n- Bücher\r\n- Same\r\n- Same ^same",
            (0, Some(3)),
        ),
        (
            "Plan @home^trip@\n- Pack *\n- Same\n- Same",
            "Pack *",
            "draft:1.2",
            "Plan @home^trip@\n- Pack *^same\n- Same ^same\n- Same",
            (0, Some(1)),
        ),
        // A seal typed on the bullet stays last.
        (
            "Plan\n- Book @home^trip@\n- Pay\n- Pack ~~",
            "Pack ~~",
            "draft:1.1",
            "Plan\n- Book ^book @home^trip@\n- Pay\n- Pack ~~^book",
            (0, Some(0)),
        ),
        // A label already typed after the token stays.
        (
            "Plan @home^trip@\n- Book\n- Pay\n- Pack ~boo|about",
            "~boo",
            "draft:1.1",
            "Plan @home^trip@\n- Book ^book\n- Pay\n- Pack ~^book|about",
            (0, Some(0)),
        ),
        // An item that ends with its route takes the ID there.
        (
            "First @home\n\nPlan @home^trip@\n- Pack &",
            "Pack &",
            "draft:1",
            "First @home^first\n\nPlan @home^trip@\n- Pack &^first",
            (0, None),
        ),
        (
            "Plan @home^trip@\n- Book\n\nMiddle\n\nCall ~",
            "Call ~",
            "draft:1.1",
            "Plan @home^trip@\n- Book ^book\n\nMiddle\n\nCall ~^book",
            (0, Some(0)),
        ),
    ] {
        let rows = picked(raw, needle);
        let row = rows
            .iter()
            .find(|row| row.task_ref == key)
            .unwrap_or_else(|| panic!("{key} in {raw:?}: {rows:?}"));
        let edited = applied(raw, needle, row);
        assert_eq!(edited, expected);
        let token = if raw.contains('|') {
            format!("{}|about", row.replacement)
        } else {
            row.replacement.clone()
        };
        assert_eq!(resolved(&edited, &token), at, "{edited:?}");
    }
}

#[test]
fn a_project_line_that_is_no_task_offers_nothing_to_pick() {
    for (raw, needle) in [
        ("Plan @home^trip@ &\n- Book", "trip@ &"),
        ("Plan @home^trip@\n- Book\n  - note &", "note &"),
        ("Plan @home^trip@\n- **Ideas** *\n  - x\n- Book", "** *"),
        ("Plan @home^trip@\n- Book\n  - note ~", "note ~"),
    ] {
        let vault = project_vault();
        let result = pick_at(&vault, raw, needle);
        assert!(result.owner.is_none(), "{raw:?}");
        let json = serde_json::to_value(&result).expect("JSON");
        let rows = json["candidates"].as_array().expect("rows");
        assert!(rows.len() > 2, "vault rows stay listed: {json}");
        for row in rows {
            assert_eq!(row["replacement"], "", "{raw:?}: {row}");
            assert_eq!(
                row["disabled_reason"],
                "only a new project's first-level task bullets can have relationships",
                "{raw:?}"
            );
        }
        let cursor = raw.find(needle).expect("needle") + needle.len();
        let shell = shell_completion(vault.path(), raw, cursor)
            .expect("shell completion");
        assert!(shell.is_none_or(|found| found.rows.is_empty()), "{raw:?}");
    }
}

#[test]
fn finished_bullets_take_links_but_no_blocking_edges() {
    let raw = |sigil: &str| {
        format!("Plan @home^trip@\n- Book\n- [x] Pay ^pay\n- Pack {sigil}")
    };
    // Waiting on a finished task is allowed, as in the vault.
    for (sigil, reason) in [
        ("&", None),
        ("*", Some("a completed task cannot be blocked")),
        ("~", None),
        ("~~", None),
    ] {
        let rows = picked(&raw(sigil), &format!("Pack {sigil}"));
        assert_eq!(rows[0].task_ref, "draft:1.2");
        assert_eq!(rows[0].disabled_reason.as_deref(), reason, "{sigil}");
        assert!(rows[1].disabled_reason.is_none(), "{sigil}");
    }
    for (sigil, blocked) in
        [("&", true), ("*", true), ("~", false), ("~~", false)]
    {
        let raw = format!("Plan @home^trip@\n- Book\n- [x] Pack {sigil}");
        let result = pick_at(&project_vault(), &raw, &format!("Pack {sigil}"));
        let json = serde_json::to_value(&result).expect("JSON");
        let milk = json["candidates"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["block_id"] == "milk")
            .expect("vault row");
        assert_eq!(milk["replacement"] == "", blocked, "{sigil}: {milk}");
        let rows = draft_only(result);
        assert_eq!(rows[0].disabled_reason.is_some(), blocked, "{sigil}");
    }
}

#[test]
fn vault_rows_read_the_bullets_own_links_and_project() {
    let vault = project_vault();
    let row = |raw: &str, needle: &str, id: &str| {
        let json =
            serde_json::to_value(pick_at(&vault, raw, needle)).expect("JSON");
        json["candidates"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["block_id"] == id)
            .unwrap_or_else(|| panic!("{id}: {json}"))
            .clone()
    };
    // A sibling's prerequisite is not this bullet's.
    let raw = "Plan @home^trip@\n- Book &home:milk\n- Pack &";
    assert_eq!(row(raw, "Pack &", "milk")["replacement"], "&home:milk");
    let raw = "Plan @home^trip@\n- Book\n- Pack &home:milk &";
    let own = row(raw, "milk &", "milk");
    assert_eq!(own["already_dependency"], true, "{own}");
    // A project cannot wait on work inside it, however deep, but its new
    // tasks can wait on the project.
    let nested =
        "Plan @work^trip@\n- Book\n\nSub @work_trip^sub@\n- Pack SIGIL";
    for raw in [
        "Plan @work^trip@\n- Pack SIGIL",
        "Plan @work^trip@ \n- Book\n- Pack SIGIL",
        nested,
    ] {
        let star = raw.replace("SIGIL", "*");
        let blocked = row(&star, "Pack *", "prj");
        assert_eq!(blocked["replacement"], "", "{star:?}: {blocked}");
        assert!(
            blocked["disabled_reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("project")),
            "{blocked}"
        );
        let amp = raw.replace("SIGIL", "&");
        assert_eq!(row(&amp, "Pack &", "prj")["replacement"], "&work:prj");
    }
    let raw = "Plan @home^trip@\n- Pack *";
    assert_eq!(row(raw, "Pack *", "prj")["replacement"], "*work:prj");
}

#[test]
fn project_rows_pick_other_items_by_name_never_as_previous() {
    // `&-` on a row is the bullet above it, so the item above the project
    // needs its ID even though it is the item before.
    let raw = "First task\n\nPlan @home^trip@\n- Pack &";
    let rows = picked(raw, "Pack &");
    assert_eq!(listed(&rows), [("draft:1", DraftTaskRelation::Above, true)]);
    assert!(rows[0].replacement.starts_with("&^"), "{rows:?}");
    let edited = applied(raw, "&", &rows[0]);
    assert_eq!(resolved(&edited, &rows[0].replacement), (0, None));

    // An item after the project still reaches `^prj` with `-`.
    let rows = picked("Plan @home^trip@\n- Book\n\nCall &", "Call &");
    assert_eq!(rows[0].replacement, "&-");
    assert_eq!(rows[0].task_ref, "draft:1");
    assert_eq!(rows[0].in_draft.relation, DraftTaskRelation::Previous);
}

#[test]
fn each_project_row_tracks_its_own_picks() {
    let first = |rows: Vec<DraftTaskCandidate>| {
        rows.into_iter()
            .find(|row| row.task_ref == "draft:1")
            .expect("first item")
    };
    // A sibling's link leaves the task pickable; the row's own does not.
    let raw = "First @home^first\n\nPlan @home^trip@\n- Book &^first\n- Pack &";
    let row = first(picked(raw, "Pack &"));
    assert!(row.disabled_reason.is_none(), "{row:?}");
    let raw = "First @home^first\n\nPlan @home^trip@\n- Book\n- Pack &^first &";
    let row = first(picked(raw, "&^first &"));
    assert_eq!(
        row.disabled_reason.as_deref(),
        Some("already added as a prerequisite")
    );
    // Naming a row is not naming its project.
    let raw = "Plan @home^trip@\n- Book ^book\n\nCall &^book &";
    let rows = picked(raw, "&^book &");
    assert_eq!(rows[0].replacement, "&-");
    assert!(rows[0].disabled_reason.is_none(), "{rows:?}");
    assert_eq!(rows[1].task_ref, "draft:1.1");
    assert!(rows[1].disabled_reason.is_some(), "{rows:?}");
}

#[test]
fn picks_that_would_close_a_loop_through_a_row_are_disabled() {
    for (raw, needle, key) in [
        (
            "First @home^first &^book\n\nPlan @home^trip@\n- Book ^book &",
            "^book &",
            "draft:1",
        ),
        // The project waits on its tasks, so none may wait on it back.
        (
            "Plan @home^trip@\n- Book ^book\n\nCall *- &",
            "*- &",
            "draft:1.1",
        ),
        // Both directions of one pair, with and without names.
        ("Plan @home^trip@\n- Book\n- Pack &- *", "&- *", "draft:1.1"),
        (
            "Plan @home^trip@\n- Book &^pack\n- Pack ^pack &",
            "^pack &",
            "draft:1.1",
        ),
    ] {
        let rows = picked(raw, needle);
        let row = rows
            .iter()
            .find(|row| row.task_ref == key)
            .unwrap_or_else(|| panic!("{raw:?}: {rows:?}"));
        assert_eq!(row.replacement, "", "{raw:?}");
        assert_eq!(
            row.disabled_reason.as_deref(),
            Some("would create a dependency cycle"),
            "{raw:?}"
        );
        assert!(row.draft_edits.is_empty() && row.final_cursor.is_none());
    }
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

    // On a bullet they also avoid IDs the moved task brings along, `prj`,
    // and a reference that nothing carries yet.
    for (raw, taken) in [
        ("Plan @home^trip@\n- Oat\n- ^milk\n- Pack &", "&^oat"),
        ("Plan @home^trip@\n- Prj\n- Pay\n- Pack &", "&^prj"),
        ("Plan @home^trip@\n- Oat\n- Pay ~^oat\n- Pack &", "&^oat"),
    ] {
        let rows = picked(raw, "Pack &");
        let row = rows
            .iter()
            .find(|row| row.task_ref == "draft:1.1")
            .expect("first bullet");
        assert!(row.disabled_reason.is_none(), "{raw:?}: {row:?}");
        assert_ne!(row.replacement, taken, "{raw:?}");
    }
}

#[test]
fn single_edit_pickers_reach_only_named_or_previous_bullets() {
    let vault = project_vault();
    let raw = "Plan @home^trip@\n- Book ^book\n- Pay\n- Go\n- Pack ";
    // `&^` never reads the vault and never edits a second line.
    let named = format!("{raw}&^");
    let rows = draft_only(result(vault.path(), &named, named.len()));
    let tokens: Vec<_> =
        rows.iter().map(|row| row.replacement.as_str()).collect();
    assert_eq!(tokens, ["&-", "&^book"]);
    assert!(rows.iter().all(|row| row.draft_edits.is_empty()));

    let typed = format!("{raw}*");
    let shell = shell_completion(vault.path(), &typed, typed.len())
        .expect("shell completion")
        .expect("rows");
    let offered: Vec<_> = shell
        .rows
        .iter()
        .filter(|row| row.group == "In this capture")
        .map(|row| row.full.as_str())
        .collect();
    assert_eq!(offered, ["*-", "*^book"]);
    assert!(shell.rows.iter().any(|row| row.full == "*home:milk"));

    // A template is not expanded yet, so its rows cannot be named here.
    let template =
        "Plan {0} @home^{0}@ %t\n- Book\n- Pay\n- Pack &\n\none\ntwo";
    for row in picked(template, "Pack &") {
        assert!(row.draft_edits.is_empty(), "{row:?}");
    }
}

#[test]
fn a_standalone_target_takes_its_id_on_its_own_line() {
    for (raw, expected) in [
        (
            "First task\n- Child\n  - Deeper\n\nMiddle\n\nOwner &",
            "First task ^first\n- Child\n  - Deeper\n\nMiddle\n\n\
             Owner &^first",
        ),
        (
            "First task ~home:milk %f\n- Child\n\nMiddle\n\nOwner &",
            "First task ~home:milk %f ^first\n- Child\n\nMiddle\n\n\
             Owner &^first",
        ),
        (
            "First task %sase: fix it\n\nMiddle\n\nOwner &",
            "First task ^first %sase: fix it\n\nMiddle\n\n\
             Owner &^first",
        ),
    ] {
        let rows = picked(raw, "Owner &");
        let row = rows
            .iter()
            .find(|row| row.in_draft.item == 1)
            .unwrap_or_else(|| panic!("item 1 in {raw:?}: {rows:?}"));
        let edited = applied(raw, "&", row);
        assert_eq!(edited, expected);
        assert_eq!(resolved(&edited, "&^first"), (0, None));
    }
}

#[test]
fn an_item_that_selects_a_task_opens_the_group_and_appears_in_it() {
    // As the owner of the reference.
    for owner in ["@home+milk", "@home:milk", "^home:milk", "@home+milk note"] {
        for sigil in ["&", "*", "~", "~~"] {
            let raw = format!("Before\n\n{owner} {sigil}\n\nAfter ^after");
            let needle = format!("{owner} {sigil}");
            let rows = picked(&raw, &needle);
            assert_eq!(
                listed(&rows),
                [
                    ("draft:1", DraftTaskRelation::Previous, true),
                    ("draft:3", DraftTaskRelation::Below, true),
                ],
                "{raw:?}"
            );
            assert_eq!(rows[1].replacement, format!("{sigil}^after"));
        }
    }
    // As its target, under its locator.
    for target in ["@home+milk", "@home:milk", "^home:milk", "@home+milk note"]
    {
        let raw = format!("{target}\n\nOwner &");
        let rows = picked(&raw, "Owner &");
        assert_eq!(
            listed(&rows),
            [("draft:1", DraftTaskRelation::Previous, true)],
            "{raw:?}"
        );
        assert_eq!(rows[0].text, "home:milk");
        assert_eq!(rows[0].replacement, "&-");
    }
    // It has no ID a later reference could use, and two tasks are no target.
    assert!(picked("@home+milk\n\nMiddle ^m\n\nOwner &", "Owner &")
        .iter()
        .all(|row| row.in_draft.item != 1));
    assert!(picked("@home+milk @home+oat\n\nOwner &", "Owner &").is_empty());
}

/// Links are plain text, so their rows read the vault, but only once.
#[test]
fn link_rows_share_one_discovery_with_the_vault_rows() {
    use crate::native::capture_dependency_tasks::discovery_count;
    let vault = project_vault();
    let raw = "Ship it @home\n\nTrip @home^trip@\n- Book\n- Pay\n\nSee ((";
    for raw in [raw.to_string(), format!("{raw}^")] {
        let before = discovery_count();
        let result =
            result_with_draft_candidates(vault.path(), &raw, raw.len(), true);
        assert_eq!(result.context, Some(CompletionContext::WikilinkTask));
        assert_eq!(discovery_count() - before, 1, "{raw:?}");
        assert_eq!(draft_only(result).len(), 4, "{raw:?}");
    }
}

#[test]
fn link_rows_need_no_owner_and_leave_vault_rows_on() {
    // This line can own no relationship.
    let raw = "Trip @home^trip@\n- Book\n- **Notes**\n  - see ((";
    let result = pick_at(&project_vault(), raw, "((");
    assert!(result.owner.is_none());
    let Candidates::DraftAware(rows) = result.candidates else {
        panic!("draft-aware candidates expected")
    };
    let vault_rows: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            DraftAwareCandidate::WikilinkTask(row) => Some(row),
            _ => None,
        })
        .collect();
    assert_eq!(vault_rows.len(), 3);
    assert!(vault_rows.iter().all(|row| row.disabled_reason.is_none()));
}

#[test]
fn a_template_lists_its_tasks_without_linking_them() {
    let raw = "Trip {0} @home^trip-{0}@ %t\n- Book ^book\n- Pay\n- see ((\n\none\ntwo";
    let rows = picked(raw, "((");
    use DraftTaskRelation::{Above, Previous};
    assert_eq!(
        listed(&rows),
        [
            ("draft:1.2", Previous, false),
            ("draft:1.1", Above, false),
            ("draft:1", Above, false),
        ]
    );
    for row in &rows {
        assert!(
            row.disabled_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("template")),
            "{row:?}"
        );
        // The placeholder is masked, so the note has no name to show.
        assert_eq!(row.link_target, None);
        assert!(row.draft_edits.is_empty());
    }
}

#[test]
fn shell_completion_offers_no_link_rows() {
    let raw = "First task\n\nSee ((";
    let shell = shell_completion(project_vault().path(), raw, raw.len())
        .expect("shell completion");
    assert!(shell.is_none_or(|shell| shell.rows.is_empty()));
}

#[test]
fn relationship_rows_carry_no_link_fields() {
    let raw = "First @home^first\n\nMiddle\n\nOwner &";
    let result = pick_at(&project_vault(), raw, "Owner &");
    for row in draft_rows(&result) {
        for key in [
            "link_target",
            "block_id",
            "block_id_suggestions",
            "cursor_after",
        ] {
            assert!(row.get(key).is_none(), "{key}: {row}");
        }
    }
}

#[test]
fn picks_that_name_another_task_keep_both_recipes() {
    let temp = draft_vault();
    write_file(&temp.path().join("note.md"), "## Ideas\n");
    let link =
        "First @note %sase:mac keep\n\nOwner ((fir %sase:mac keep )) word";
    let linked = "First @note^first %sase:mac keep\n\nOwner [[note#^first]] %sase:mac keep )) word";
    let relation =
        "First @note %sase:mac keep\n\nMiddle\n\nOwner ~ %sase:mac keep";
    let related = "First @note^first %sase:mac keep\n\nMiddle\n\nOwner ~^first %sase:mac keep";
    for (raw, needle, want) in [
        (link, "((fir", linked),
        (link, "((", linked),
        (relation, "~", related),
    ] {
        let value = pick_at(&temp, raw, needle);
        let row = draft_rows(&value)
            .into_iter()
            .find(|row| {
                row["in_draft"]["item"] == 1 && row["disabled_reason"].is_null()
            })
            .unwrap_or_else(|| panic!("first task at {needle:?}: {value:?}"));
        let edits = row["draft_edits"].as_array().expect("draft edits");
        assert_eq!(edits.len(), 2, "{row}");
        let mut edited = raw.to_string();
        for edit in edits.iter().rev() {
            let at = |key: &str| edit[key].as_u64().unwrap() as usize;
            edited.replace_range(
                at("start")..at("end"),
                edit["replacement"].as_str().unwrap(),
            );
        }
        assert_eq!(edited, want, "{needle:?}");
    }

    let parsed = crate::native::capture_language::parse_for_editor(related);
    assert_eq!(parsed.items[0].block_id.as_deref(), Some("first"));
    let owner = parsed.items.last().expect("owner item");
    assert_eq!(
        owner.relations[0].draft_resolution.as_ref().unwrap().item,
        0
    );
}
