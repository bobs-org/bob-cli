//! Row ownership of relationship modifiers in a sealed project note: each
//! first-level task row owns the modifiers on its own line, in the
//! execution parser and the editor parser alike.

use super::*;
use crate::native::capture_language::editor_model::RelationshipOwner;

/// One row as `(body, task ID, typed modifiers)`.
type Row = (String, Option<String>, Vec<String>);

fn rows(sub_bullets: &[AuthoredSubBullet]) -> Vec<Row> {
    sub_bullets
        .iter()
        .map(|bullet| {
            let mut raws: Vec<(Option<(usize, usize)>, String)> = Vec::new();
            if let Some(owned) = bullet.relationships.as_deref() {
                for entry in
                    owned.dependencies.iter().chain(&owned.blocked_tasks)
                {
                    raws.push((entry.span, entry.raw.clone()));
                }
                for entry in &owned.relations {
                    raws.push((entry.span, entry.raw.clone()));
                }
            }
            raws.sort();
            (
                bullet.body.clone(),
                bullet.task_id.as_ref().map(|id| id.block_id.clone()),
                raws.into_iter().map(|(_, raw)| raw).collect(),
            )
        })
        .collect()
}

fn row(body: &str, id: Option<&str>, raws: &[&str]) -> Row {
    (
        body.to_string(),
        id.map(str::to_string),
        raws.iter().map(|raw| raw.to_string()).collect(),
    )
}

/// Parse a valid project draft both ways, prove the parsers agree on every
/// row and that no modifier reaches the item itself, and return the rows.
fn owned_rows(raw: &str) -> Vec<Row> {
    let executed =
        execute(raw).unwrap_or_else(|error| panic!("{raw:?}: {error}"));
    assert!(
        matches!(executed.kind, CaptureKind::ProjectNote { .. }),
        "{raw:?}"
    );
    assert!(executed.dependencies.is_empty(), "{raw:?}");
    assert!(executed.blocked_tasks.is_empty(), "{raw:?}");
    assert!(executed.relations.is_empty(), "{raw:?}");
    assert!(executed.dependency_target.is_none(), "{raw:?}");

    let edited = editor(raw);
    assert!(
        codes(&edited).is_empty(),
        "{raw:?}: {:?}",
        edited.diagnostics
    );
    let item = &edited.items[0];
    assert!(item.needs.is_empty(), "{raw:?}: {:?}", item.needs);
    assert!(item.dependency_target.is_none(), "{raw:?}");
    assert_eq!(item.sub_bullets, executed.sub_bullets, "{raw:?}");
    for (owner, range) in entry_owners(item) {
        assert_eq!(owner, RelationshipOwner::ProjectRow, "{raw:?} {range:?}");
    }
    let rows = rows(&executed.sub_bullets);
    // Every modifier the editor lists landed on exactly one row.
    assert_eq!(
        entry_owners(item).len(),
        rows.iter().map(|row| row.2.len()).sum::<usize>(),
        "{raw:?}"
    );
    rows
}

fn entry_owners(
    item: &EditorItemParse,
) -> Vec<(RelationshipOwner, (usize, usize))> {
    item.dependencies
        .iter()
        .chain(&item.blocked_tasks)
        .map(|entry| (entry.owner, (entry.start, entry.end)))
        .chain(
            item.relations
                .iter()
                .map(|entry| (entry.owner, (entry.start, entry.end))),
        )
        .collect()
}

/// Both parsers refuse `raw` with `code` over `text`, and execution reports
/// the editor's sentence.
fn assert_refused(raw: &str, code: &str, text: &str) {
    let edited = editor(raw);
    let found = edited
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == code)
        .unwrap_or_else(|| panic!("{raw:?}: {:?}", edited.diagnostics));
    let (start, end) = found.range.expect("range");
    assert_eq!(&raw[start..end], text, "{raw:?}");
    let error = execute_draft(raw).expect_err(raw);
    assert!(error.contains(&found.message), "{raw:?}: {error}");
}

fn execution_code(raw: &str) -> Option<&'static str> {
    parse_capture_draft_with_options_coded(
        raw,
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err(raw)
    .code
}

#[test]
fn sibling_rows_own_only_their_own_lines() {
    let raw = concat!(
        "Plan trip @home^trip@\n",
        "- Book hotel &home:milk *home:bank\n",
        "- Pack bags\n",
        "- Tell Ana ~home:milk|why ~~home:bank &work:call",
    );
    assert_eq!(
        owned_rows(raw),
        vec![
            row("Book hotel", None, &["&home:milk", "*home:bank"]),
            row("Pack bags", None, &[]),
            row(
                "Tell Ana",
                None,
                &["~home:milk|why", "~~home:bank", "&work:call"]
            ),
        ]
    );
}

#[test]
fn rows_with_the_same_title_stay_apart() {
    // The empty bullet leaves no row, so list positions and line numbers
    // disagree from there on.
    let raw = concat!(
        "Plan trip @home^trip@\n",
        "- Call\n",
        "- \n",
        "- Call &home:milk\n",
        "- Call *home:bank",
    );
    assert_eq!(
        owned_rows(raw),
        vec![
            row("Call", None, &[]),
            row("Call", None, &["&home:milk"]),
            row("Call", None, &["*home:bank"]),
        ]
    );
}

#[test]
fn modifiers_sit_on_either_side_of_an_id_and_a_trailing_seal() {
    for (line, id) in [
        ("- Book &home:milk ^book", "book"),
        ("- Book ^book &home:milk", "book"),
        ("- Book &home:milk :book", "book"),
        ("- Book :book &home:milk", "book"),
        ("- Book %p1 &home:milk ^book", "book"),
        ("- Book ^book &home:milk %s2", "book"),
    ] {
        let raw = format!("Plan trip @home^trip@\n- Pack\n{line}");
        assert_eq!(
            owned_rows(&raw),
            vec![
                row("Pack", None, &[]),
                row("Book", Some(id), &["&home:milk"])
            ],
            "{raw:?}"
        );
    }
    // The seal may close the last bullet, on either side of the modifiers.
    for line in [
        "- Book &home:milk ^book @home^trip@",
        "- Book ^book &home:milk @home^trip@",
        "- Book ^book @home^trip@ &home:milk",
    ] {
        let raw = format!("Plan trip\n- Pack *home:bank\n{line}");
        assert_eq!(
            owned_rows(&raw),
            vec![
                row("Pack", None, &["*home:bank"]),
                row("Book", Some("book"), &["&home:milk"]),
            ],
            "{raw:?}"
        );
    }
}

#[test]
fn offers_and_named_pomodoros_use_the_same_rows() {
    for raw in [
        "Plan trip @home:trip@\n- Book &home:milk",
        "Plan trip @home:trip@#deep\n- Book &home:milk :book",
        "Plan trip @home^trip@#deep\n- Book &home:milk :book",
    ] {
        let found = owned_rows(raw);
        assert_eq!(found.len(), 1, "{raw:?}");
        assert_eq!(found[0].2, vec!["&home:milk".to_string()], "{raw:?}");
    }
}

#[test]
fn spans_and_modifiers_keep_their_utf8_ranges() {
    let raw =
        "Reise planen – Köln @home^trip@\n- Café buchen ☕ &home:milk ^café-1";
    // The ID is malformed on purpose: ranges must hold on the way there.
    assert_eq!(codes(&editor(raw)), vec!["invalid_project_task_id"]);
    let raw =
        "Reise planen – Köln @home^trip@\n- Café buchen ☕ &home:milk ~~work:u|señal ^cafe";
    let parsed = execute(raw).expect("parses");
    let owned = parsed.sub_bullets[0].relationships.as_deref().expect("row");
    let (start, end) = owned.dependencies[0].span.expect("span");
    assert_eq!(&raw[start..end], "&home:milk");
    let (start, end) = owned.relations[0].span.expect("span");
    assert_eq!(&raw[start..end], "~~work:u|señal");
    let nested = "Reise – Köln @home^trip@\n- Café ☕\n  - Notiz ☕ *home:milk";
    assert_refused(nested, "misplaced_project_relationship", "*home:milk");
}

#[test]
fn a_named_or_checkbox_bold_bullet_is_a_task_and_a_plain_one_is_a_section() {
    for (line, id) in [
        ("- **Research** &home:milk ^research", Some("research")),
        ("- [ ] **Research** &home:milk", None),
    ] {
        let raw = format!("Plan trip @home^trip@\n{line}\n  - note");
        let found = owned_rows(&raw);
        assert_eq!(found[0].1.as_deref(), id, "{raw:?}");
        assert_eq!(found[0].2, vec!["&home:milk".to_string()], "{raw:?}");
        assert!(found[1].2.is_empty(), "{raw:?}");
    }
    for rest in ["\n  - note", " %c", " %c\n  - note"] {
        let raw =
            format!("Plan trip @home^trip@\n- **Research** &home:milk{rest}");
        assert_eq!(
            codes(&editor(&raw)),
            vec!["misplaced_project_relationship"],
            "{raw:?}"
        );
        assert_refused(&raw, "misplaced_project_relationship", "&home:milk");
        assert_eq!(
            execution_code(&raw),
            Some("misplaced_project_relationship"),
            "{raw:?}"
        );
    }
}

#[test]
fn lines_that_are_not_tasks_refuse_modifiers_and_keep_their_neighbours() {
    for (line, text) in [
        // Notes and requirements belong to their row.
        ("  - note &home:milk", "&home:milk"),
        ("  - [ ] works offline *home:bank", "*home:bank"),
        ("  - ~~home:bank", "~~home:bank"),
        // Lines that would leave no bullet behind.
        ("- &home:milk", "&home:milk"),
        ("- [ ] &home:milk", "&home:milk"),
        ("- %c &home:milk", "&home:milk"),
        ("  - %c ~home:milk", "~home:milk"),
    ] {
        let raw = format!(
            "Plan trip @home^trip@\n- Book *work:call\n{line}\n- Pack ~work:call"
        );
        let edited = editor(&raw);
        assert_eq!(
            codes(&edited),
            vec!["misplaced_project_relationship"],
            "{raw:?}"
        );
        assert_refused(&raw, "misplaced_project_relationship", text);
        // The rows around it keep their own, and the item still owns none.
        let item = &edited.items[0];
        assert!(!item.needs.contains(&Need::DependencyTarget), "{raw:?}");
        let owned = rows(&item.sub_bullets)
            .into_iter()
            .filter(|row| !row.2.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(
            owned,
            vec![
                row("Book", None, &["*work:call"]),
                row("Pack", None, &["~work:call"]),
            ],
            "{raw:?}"
        );
        assert_eq!(
            entry_owners(item)
                .iter()
                .filter(|(owner, _)| *owner == RelationshipOwner::Misplaced)
                .count(),
            1,
            "{raw:?}"
        );
    }
}

#[test]
fn moves_and_choices_never_own_a_modifier() {
    for (line, code) in [
        ("- ^bank &home:milk", "move_bullet_text"),
        ("- :bank &home:milk", "move_bullet_text"),
        ("- ^^ &home:milk", "move_choice_text"),
    ] {
        let raw = format!("Plan trip @home^trip@\n- Book\n{line}");
        let edited = editor(&raw);
        assert_eq!(codes(&edited), vec![code], "{raw:?}");
        assert_eq!(execution_code(&raw), Some(code), "{raw:?}");
        assert!(edited.items[0]
            .sub_bullets
            .iter()
            .all(|bullet| bullet.relationships.is_none()));
    }
    // A clean move beside an owning row leaves both alone.
    assert_eq!(
        owned_rows("Plan trip @home^trip@\n- ^bank\n- Book &home:milk\n- ^^"),
        vec![
            row("", None, &[]),
            row("Book", None, &["&home:milk"]),
            row("", None, &[]),
        ]
    );
}

#[test]
fn the_project_line_still_owns_nothing() {
    for raw in [
        "Plan trip &home:milk @home^trip@\n- Book *home:bank",
        "&home:milk Plan trip @home^trip@\n- Book",
        "Plan trip &home:milk\n- Book *home:bank @home^trip@",
        "Plan trip &home:milk @home:trip@\n- Book *home:bank",
    ] {
        let edited = editor(raw);
        assert_eq!(
            codes(&edited),
            vec!["dependency_unsupported_target"],
            "{raw:?}"
        );
        // The refusal names the project line's own modifier, not a row's.
        assert!(
            edited.diagnostics[0].message.contains("'&note:block-id'"),
            "{raw:?}"
        );
        assert_eq!(
            edited.items[0].needs,
            vec![Need::DependencyTarget],
            "{raw:?}"
        );
        let error = execute(raw).expect_err(raw);
        assert!(error.contains("project-note capture"), "{raw:?}: {error}");
    }
    // A row's modifier never stands in for the project's missing text.
    let raw = "@@work\n- Book &home:milk @home^trip@";
    assert!(execute(raw).is_err());
}

#[test]
fn id_diagnostics_win_over_the_modifier_on_the_same_line() {
    for (raw, code) in [
        (
            "Plan @home^trip@\n- A &home:milk ^a\n- B *home:bank ^a",
            "duplicate_project_task_id",
        ),
        (
            "Plan @home^trip@\n- A &home:milk ^prj",
            "invalid_project_task_id",
        ),
        (
            "Plan @home^trip@\n- &home:milk ^a",
            "invalid_project_task_id",
        ),
        (
            "Plan @home^trip@\n- [x] A &home:milk :a",
            "invalid_project_task_id",
        ),
        (
            "Plan @home^trip@\n- ^bank\n- A &home:milk ^bank",
            "move_bullet_id_collision",
        ),
    ] {
        assert_eq!(codes(&editor(raw)), vec![code], "{raw:?}");
        assert!(execute(raw).is_err(), "{raw:?}");
    }
    let nested = "Plan @home^trip@\n- A\n  - note &home:milk ^a";
    assert_eq!(
        codes(&editor(nested)),
        vec![
            "misplaced_project_task_id",
            "misplaced_project_relationship"
        ]
    );
}

#[test]
fn unfinished_and_malformed_modifiers_keep_their_own_reports() {
    for (tail, need) in [
        ("&", Need::TaskDependency),
        ("&home:", Need::TaskDependency),
        ("*home:", Need::BlockedTask),
        ("~home:", Need::RelationTarget),
        ("~~home:milk|", Need::RelationLabel),
    ] {
        let raw = format!("Plan @home^trip@\n- A &work:call {tail}");
        let edited = editor(&raw);
        assert!(codes(&edited).is_empty(), "{raw:?}: {:?}", codes(&edited));
        assert_eq!(edited.items[0].needs, vec![need], "{raw:?}");
        assert!(execute(&raw).is_err(), "{raw:?}");

        // On a nested line the same token is also in the wrong place.
        let raw = format!("Plan @home^trip@\n- A\n  - note {tail}");
        let edited = editor(&raw);
        assert_eq!(
            codes(&edited),
            vec!["misplaced_project_relationship"],
            "{raw:?}"
        );
        assert_eq!(edited.items[0].needs, vec![need], "{raw:?}");
    }
    // An unfinished ID turns the item incomplete without disowning rows.
    let edited = editor("Plan @home^trip@\n- A &home:milk ^");
    assert!(codes(&edited).is_empty());
    assert_eq!(edited.items[0].needs, vec![Need::BlockId]);
    assert_eq!(
        entry_owners(&edited.items[0])[0].0,
        RelationshipOwner::ProjectRow
    );
    for raw in [
        "Plan @home^trip@\n- A ~~~home:milk",
        "Plan @home^trip@\n  - A ~~~home:milk",
    ] {
        assert!(
            !codes(&editor(raw)).contains(&"misplaced_project_relationship"),
            "{raw:?}"
        );
        assert!(execute(raw).is_err(), "{raw:?}");
    }
}

#[test]
fn escaped_and_protected_text_stays_text() {
    let raw = concat!(
        "Plan @home^trip@\n",
        "- Run \\&home:milk\n",
        "- Read `a &home:milk`\n",
        "- See [[a &home:milk]]\n",
        "- Mix &home:milk into text\n",
        "- Do \\*home:bank &home:milk",
    );
    assert_eq!(
        owned_rows(raw),
        vec![
            row("Run &home:milk", None, &[]),
            row("Read `a &home:milk`", None, &[]),
            row("See [[a &home:milk]]", None, &[]),
            row("Mix &home:milk into text", None, &[]),
            row("Do *home:bank", None, &["&home:milk"]),
        ]
    );
}

#[test]
fn draft_references_on_rows_never_resolve_as_the_items() {
    let raw =
        "Buy milk\n\nPlan @home^trip@\n- A ^a\n- B &- *^a ~- ^b\n\nCall &-";
    let edited = editor(raw);
    assert!(codes(&edited).is_empty(), "{:?}", edited.diagnostics);
    let project = &edited.items[1];
    assert!(project
        .dependencies
        .iter()
        .chain(&project.blocked_tasks)
        .all(|entry| entry.draft_ref.is_some()
            && entry.draft_resolution.is_none()));
    assert!(project.relations[0].draft_resolution.is_none());
    // `&-` after the project keeps today's target, the item before it.
    let after = edited.items[2].dependencies[0]
        .draft_resolution
        .as_ref()
        .expect("resolved");
    assert_eq!(after.item, 1);

    let executed = execute_draft(raw).expect("parses");
    assert_eq!(
        rows(&executed.items[1].parsed.sub_bullets)[1].2,
        vec!["&-", "*^a", "~-"]
    );
    assert!(executed.items[1].parsed.dependencies.is_empty());
}

#[test]
fn other_items_keep_item_wide_modifiers() {
    for raw in [
        "Book hotel &home:milk\n- note *home:bank\n- &work:call",
        "Book hotel @home^book\n- note &home:milk",
    ] {
        let executed = execute(raw).expect(raw);
        assert!(!executed.dependencies.is_empty(), "{raw:?}");
        assert!(executed
            .sub_bullets
            .iter()
            .all(|bullet| bullet.relationships.is_none()));
        let edited = editor(raw);
        assert!(codes(&edited).is_empty(), "{raw:?}");
        assert!(entry_owners(&edited.items[0])
            .iter()
            .all(|(owner, _)| *owner == RelationshipOwner::Item));
        assert_eq!(edited.items[0].sub_bullets, executed.sub_bullets);
    }
}
