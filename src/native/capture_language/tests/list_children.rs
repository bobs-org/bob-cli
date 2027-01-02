//! Child lines of a task-list bullet read exactly like the child lines of
//! the ordinary `<bullet text> @route` task: the same completion field, the
//! same `needs`, and the same relationship facts. A list bullet is its
//! item's first line, so its children start one raw level deeper; every
//! orphan check must count levels after that shift.

use super::super::editor_model::DependencyTargetKind;
use super::super::tokens::parent_task_selector_tokens;
use super::*;

/// A `@work` list draft and the ordinary draft it equals, each ending where
/// a child line's trailing marker goes.
const TWINS: &[(&str, &str)] = &[
    // A note child, first and later.
    ("@work\n- task one\n  - note ", "task one @work\n- note "),
    (
        "@work\n- task one\n  - first\n  - note ",
        "task one @work\n- first\n- note ",
    ),
    // A child of the second bullet.
    (
        "@work\n- other\n  - sub\n- task one\n  - note ",
        "task one @work\n- note ",
    ),
    // A requirement child, deeper requirements, and a requirement's note.
    (
        "@work\n- task one\n  - [ ] r1 ",
        "task one @work\n- [ ] r1 ",
    ),
    (
        "@work\n- task one\n  - note\n    - deep ",
        "task one @work\n- note\n  - deep ",
    ),
    (
        "@work\n- task one\n  - [ ] r1\n    - [ ] r2 ",
        "task one @work\n- [ ] r1\n  - [ ] r2 ",
    ),
    (
        "@work\n- task one\n  - [ ] r1\n    - [ ] r2\n      - [ ] r3 ",
        "task one @work\n- [ ] r1\n  - [ ] r2\n    - [ ] r3 ",
    ),
    (
        "@work\n- task one\n  - [ ] r1\n    - [ ] r2\n      - seen in March ",
        "task one @work\n- [ ] r1\n  - [ ] r2\n    - seen in March ",
    ),
];

/// The completion field at the end of `prefix` plus `token`, with its
/// replacement made relative to the token.
fn trailing_field(
    prefix: &str,
    token: &str,
) -> Option<(CompletionContext, String, (usize, usize))> {
    let raw = format!("{prefix}{token}");
    field(&raw, raw.len()).map(|field| {
        (
            field.context,
            field.query,
            (
                field.replacement.0 - prefix.len(),
                field.replacement.1 - prefix.len(),
            ),
        )
    })
}

/// The last item of the parsed draft `prefix` plus `token`.
fn last_item(prefix: &str, token: &str) -> EditorItemParse {
    editor(&format!("{prefix}{token}"))
        .items
        .pop()
        .expect("one item")
}

/// The item's `needs` as an order-free set.
fn needs_of(item: &EditorItemParse) -> Vec<&'static str> {
    let mut needs: Vec<&'static str> =
        item.needs.iter().map(|need| need.label()).collect();
    needs.sort_unstable();
    needs
}

/// The kinds of the spans that start at or after `from`.
fn kinds_from(item: &EditorItemParse, from: usize) -> Vec<SpanKind> {
    let mut kinds: Vec<(usize, SpanKind)> = item
        .spans
        .iter()
        .filter(|span| span.start >= from)
        .map(|span| (span.start, span.kind))
        .collect();
    kinds.dedup();
    kinds.into_iter().map(|(_, kind)| kind).collect()
}

/// Both line endings of one twin pair.
fn endings(list: &str, plain: &str) -> [(String, String); 2] {
    [
        (list.to_string(), plain.to_string()),
        (list.replace('\n', "\r\n"), plain.replace('\n', "\r\n")),
    ]
}

#[test]
fn every_marker_opens_the_same_picker_as_under_an_ordinary_task() {
    for (list, plain) in TWINS {
        for (list, plain) in endings(list, plain) {
            for token in [
                "&",
                "&wo",
                "&work:",
                "&work:wo",
                "*wo",
                "*work:wo",
                "~",
                "~wo",
                "~~wo",
                "~work:wo",
                "~work:wo|",
                "~work:wo|see",
                "@",
                "@wo",
                "@work+w",
                "+",
                "+Exi",
            ] {
                let expected = trailing_field(&plain, token);
                assert!(expected.is_some(), "{plain:?} {token:?} completes");
                assert_eq!(
                    trailing_field(&list, token),
                    expected,
                    "{list:?} {token:?}"
                );
            }
        }
    }
}

#[test]
fn open_relationship_markers_report_their_need_until_complete() {
    for (list, plain) in TWINS {
        for (list, plain) in endings(list, plain) {
            for (token, need) in [
                ("&", Some("task_dependency")),
                ("&wo", Some("task_dependency")),
                ("&work:", Some("task_dependency")),
                ("&work:wo", None),
                ("*wo", Some("blocked_task")),
                ("*work:wo", None),
                ("~", Some("relation_target")),
                ("~wo", Some("relation_target")),
                ("~~work:", Some("relation_target")),
                ("~work:wo|", Some("relation_label")),
                ("~work:wo|see", None),
            ] {
                let item = last_item(&list, token);
                let twin = last_item(&plain, token);
                let expected: Vec<&str> = need.into_iter().collect();
                assert_eq!(needs_of(&item), expected, "{list:?} {token:?}");
                assert_eq!(needs_of(&twin), expected, "{plain:?} {token:?}");
                assert!(
                    item.diagnostics.is_empty(),
                    "{list:?} {token:?}: {:?}",
                    item.diagnostics
                );
                assert_eq!(item.mode, twin.mode, "{list:?} {token:?}");
                assert_eq!(
                    kinds_from(&item, list.len()),
                    kinds_from(&twin, plain.len()),
                    "{list:?} {token:?}"
                );
            }
        }
    }
}

#[test]
fn a_child_line_holding_only_a_marker_reads_like_its_twin() {
    let (list, plain) = ("@work\n- task one\n  - ", "task one @work\n- ");
    for token in ["&", "&wo", "&work:wo", "~", "~wo", "~work:wo|see", "@wo"] {
        assert_eq!(
            trailing_field(list, token),
            trailing_field(plain, token),
            "{token:?}"
        );
    }
    for token in ["&", "&wo", "&work:wo", "~", "~wo", "~work:wo|see"] {
        let item = last_item(list, token);
        let twin = last_item(plain, token);
        assert_eq!(needs_of(&item), needs_of(&twin), "{token:?}");
        assert_eq!(
            sub_bullet_bodies(&item.sub_bullets),
            sub_bullet_bodies(&twin.sub_bullets),
            "{token:?}"
        );
        assert!(item.diagnostics.is_empty(), "{token:?}");
    }
    assert_eq!(needs_of(&last_item(list, "&wo")), vec!["task_dependency"]);
}

#[test]
fn list_items_carry_the_relationship_facts_the_pickers_read() {
    let draft = "@work\n- task one ^new &work:a\n  - note *work:b\n  - [ ] r1 ~work:c|see\n    - [ ] r2 &wo";
    let item = editor(draft).items.pop().expect("one item");
    let pair =
        |entry: &DependencyEntry| (entry.note.clone(), entry.block_id.clone());
    assert_eq!(
        item.dependencies.iter().map(pair).collect::<Vec<_>>(),
        vec![("work".to_string(), "a".to_string())]
    );
    assert_eq!(
        item.blocked_tasks.iter().map(pair).collect::<Vec<_>>(),
        vec![("work".to_string(), "b".to_string())]
    );
    assert_eq!(item.relations.len(), 1);
    assert_eq!(item.relations[0].block_id, "c");
    let target = item.dependency_target.expect("the bullet's new task");
    assert_eq!(target.kind, DependencyTargetKind::NewTask);
    assert_eq!(target.route.as_deref(), Some("work"));
    assert_eq!(target.block_id.as_deref(), Some("new"));
    assert!(!target.inherited);

    // No relationship, no target: ordinary lists are unchanged.
    let item = editor("@work\n- task one\n  - note").items.pop().unwrap();
    assert!(item.dependency_target.is_none());
}

#[test]
fn the_list_bullet_line_reports_its_open_relationship_needs() {
    for (token, need) in [
        ("&wo", "task_dependency"),
        ("*wo", "blocked_task"),
        ("~wo", "relation_target"),
        ("~work:wo|", "relation_label"),
    ] {
        let item = last_item("@work\n- task one ", token);
        assert_eq!(needs_of(&item), vec![need], "{token:?}");
        assert!(item.diagnostics.is_empty(), "{token:?}");
    }
    // An unfinished ID on the same line keeps its own need.
    let item = last_item("@work\n- task one ^ ", "&wo");
    assert_eq!(item.mode, EditorMode::Incomplete);
    assert_eq!(needs_of(&item), vec!["block_id", "task_dependency"]);
}

#[test]
fn malformed_relationships_on_list_lines_are_diagnosed() {
    for prefix in ["@work\n- task one ", "@work\n- task one\n  - note "] {
        for (token, code) in [
            ("&work:a:b", "invalid_dependency"),
            ("*work:a:b", "invalid_dependency"),
            ("~work:a:b", "invalid_relation"),
        ] {
            let raw = format!("{prefix}{token}");
            assert_eq!(codes(&editor(&raw)), vec![code], "{raw:?}");
            assert!(execute_draft(&raw).is_err(), "{raw:?}");
        }
    }
}

#[test]
fn open_route_and_parent_markers_keep_the_list_refusal() {
    // Every bullet files into the header's note, so `@` and `+` have no
    // finished form under it: the refusal stays, and the open marker stays
    // visible beside it so its picker can open.
    for prefix in ["@work\n- task one ", "@work\n- task one\n  - note "] {
        for token in ["+", "+Exi"] {
            let item = last_item(prefix, token);
            assert_eq!(
                needs_of(&item),
                vec!["task_parent"],
                "{prefix:?} {token:?}"
            );
            assert_eq!(
                kinds_from(&item, prefix.len()),
                vec![SpanKind::InteractivePlaceholder],
                "{prefix:?} {token:?}"
            );
            let refused = format!("{prefix}{token}");
            assert_eq!(codes(&editor(&refused)), vec!["list_bullet_marker"]);
            assert!(execute_draft(&refused).is_err(), "{refused:?}");
        }
        let item = last_item(prefix, "@wo");
        assert!(needs_of(&item).is_empty(), "{prefix:?}");
        assert_eq!(kinds_from(&item, prefix.len()), vec![SpanKind::Route]);
        let refused = format!("{prefix}@wo");
        assert_eq!(codes(&editor(&refused)), vec!["list_bullet_marker"]);
    }
    // The refusal names the trailing selector, not earlier `+` prose.
    let raw = "@work\n- task one\n  - a + b +";
    let parsed = editor(raw);
    assert_eq!(
        parsed.diagnostics[0].range,
        Some((raw.len() - 1, raw.len()))
    );
}

#[test]
fn relationships_need_a_task_owner_on_section_lists() {
    for raw in [
        "@work#Ideas\n- idea &work:wo",
        "@work#Ideas\n- idea\n  - detail &work:wo",
    ] {
        let parsed = editor(raw);
        assert_eq!(
            codes(&parsed),
            vec!["dependency_unsupported_target"],
            "{raw:?}"
        );
        assert!(parsed.items[0].dependency_target.is_none());
        assert!(execute_draft(raw).is_err(), "{raw:?}");
    }
}

#[test]
fn real_orphans_still_get_nothing() {
    for raw in [
        // No first-level bullet before the nested line.
        "task one @work\n  - note ",
        // The first-level bullet keeps no text, so it owns nothing.
        "task one @work\n- &work:wo\n  - note ",
        // An ownerless list block, on its first and a later line.
        "@work\n  - note ",
        "@work\n  - a\n  - note ",
        "@work\n  - a\n  - note\n- task ",
        // A skipped level.
        "@work\n- task one\n    - note ",
        "@work\n- task one\n  - note\n      - jump ",
    ] {
        // The marker goes on the orphaned line, even with a bullet below.
        let (head, tail) = match raw.strip_suffix("\n- task ") {
            Some(head) => (format!("{head} "), "\n- task"),
            None => (raw.to_string(), ""),
        };
        for token in ["&wo", "*wo", "~wo", "~work:wo|", "@wo", "+Exi"] {
            let draft = format!("{head}{token}{tail}");
            let cursor = head.len() + token.len();
            assert_eq!(field(&draft, cursor), None, "{draft:?}");
            let parsed = editor(&draft);
            assert!(
                !parsed
                    .items
                    .iter()
                    .any(|item| item.needs.contains(&Need::TaskParent)),
                "{draft:?}"
            );
            let split = split_capture_draft(&draft);
            assert!(
                parent_task_selector_tokens(&split.items[0]).is_empty(),
                "{draft:?}"
            );
            assert!(execute_draft(&draft).is_err(), "{draft:?}");
        }
    }
}

#[test]
fn finished_child_relationships_execute_like_the_ordinary_task() {
    for (list, plain) in TWINS {
        for token in ["&work:wo", "*work:wo", "~work:wo|see"] {
            let list_raw = format!("{list}{token}");
            let plain_raw = format!("{plain}{token}");
            let listed = execute_draft(&list_raw).expect("list executes");
            let plained = execute_draft(&plain_raw).expect("plain executes");
            let listed = &listed.items.last().expect("list item").parsed;
            let plained = &plained.items.last().expect("plain item").parsed;
            assert_eq!(listed.body, plained.body, "{list_raw:?}");
            assert_eq!(listed.route, plained.route, "{list_raw:?}");
            assert_eq!(
                sub_bullet_bodies(&listed.sub_bullets),
                sub_bullet_bodies(&plained.sub_bullets),
                "{list_raw:?}"
            );
            assert_eq!(
                (
                    listed.dependencies.len(),
                    listed.blocked_tasks.len(),
                    listed.relations.len(),
                ),
                (
                    plained.dependencies.len(),
                    plained.blocked_tasks.len(),
                    plained.relations.len(),
                ),
                "{list_raw:?}"
            );
        }
    }
}

#[test]
fn typing_aliases_follow_the_list_child_pickers() {
    let child = "@work\n- task one\n  - note ";
    for (typed, sigil) in [(".", "&"), (";", "*"), (",", "+")] {
        let raw = format!("{child}{typed}");
        let rewrite = rewrite_draft(&raw, Some(raw.len()));
        assert_alias_applied(&raw, &rewrite);
        assert_eq!(rewrite.text, format!("{child}{sigil}"), "{raw:?}");
    }
    // The header already routes the bullet itself, so `.` means `&` there
    // too instead of an `@` every list refuses.
    let raw = "@work\n- task one .";
    let rewrite = rewrite_draft(raw, Some(raw.len()));
    assert_alias_applied(raw, &rewrite);
    assert_eq!(rewrite.text, "@work\n- task one &");
}
